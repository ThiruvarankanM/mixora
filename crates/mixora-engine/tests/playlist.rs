#![cfg(feature = "gstreamer")]

use std::path::PathBuf;
use std::sync::mpsc::Receiver;
use std::time::{Duration, Instant};

use mixora_core::{
    Action, Event, FrameRate, InputId, InputSource, Playback, Playlist, Show, VideoFormat,
};
use mixora_engine::Engine;
use mixora_render::{Output, RenderError};

const LIST: InputId = InputId(1);
const RED: usize = 0;
const GREEN: usize = 1;
const BLUE: usize = 2;

fn fixture(name: &str) -> PathBuf {
    PathBuf::from(env!("CARGO_MANIFEST_DIR"))
        .join("tests/fixtures")
        .join(name)
}

fn picture(test: &str, channel: usize) -> PathBuf {
    let dir = PathBuf::from(env!("CARGO_TARGET_TMPDIR")).join(format!("playlist-{test}"));
    std::fs::create_dir_all(&dir).unwrap();
    let path = dir.join(format!("{channel}.png"));
    let mut color = [0, 0, 0, 255];
    color[channel] = 255;
    image::RgbaImage::from_pixel(32, 18, image::Rgba(color))
        .save(&path)
        .unwrap();
    path
}

fn play(files: Vec<PathBuf>, still_ms: u32, looping: bool) -> Option<(Engine, Receiver<Event>)> {
    let show = Show::new(VideoFormat {
        width: 32,
        height: 18,
        frame_rate: FrameRate::FPS_60,
    })
    .unwrap();
    let mut engine = match Engine::new(show) {
        Ok(engine) => engine,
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
    let events = engine.subscribe();
    let mut playlist = Playlist::new(files);
    playlist.still_ms = still_ms;
    let source = InputSource::Playlist {
        playlist,
        playback: Playback {
            playing: true,
            looping,
        },
    };
    engine
        .apply(Action::AddInput {
            name: "List".into(),
            source,
        })
        .unwrap();
    engine.apply(Action::SetProgram { input: LIST }).unwrap();
    Some((engine, events))
}

fn run(engine: &mut Engine, millis: u64) {
    engine
        .run_for(Duration::from_millis(millis), |_, _| {})
        .unwrap();
}

fn shows(engine: &Engine, channel: usize) -> bool {
    let pixels = engine.renderer().read_pixels(Output::Program).unwrap();
    (0..3).all(|c| {
        if c == channel {
            pixels[c] > 200
        } else {
            pixels[c] < 60
        }
    })
}

/// Opening media takes seconds on a busy machine.
fn wait(engine: &mut Engine, what: &str, mut done: impl FnMut(&Engine) -> bool) {
    let end = Instant::now() + Duration::from_secs(20);
    while !done(engine) {
        assert!(Instant::now() < end, "{what}");
        run(engine, 50);
    }
}

fn list(engine: &Engine) -> (usize, Playback) {
    match &engine.show().input(LIST).unwrap().source {
        InputSource::Playlist { playlist, playback } => (playlist.item, *playback),
        other => panic!("{other:?}"),
    }
}

fn items(events: &Receiver<Event>) -> Vec<usize> {
    events
        .try_iter()
        .filter_map(|event| match event {
            Event::PlaylistItemChanged { item, .. } => Some(item),
            _ => None,
        })
        .collect()
}

#[test]
fn files_play_one_after_another_and_the_last_picture_stays() {
    let files = vec![
        picture("order", GREEN),
        fixture("red.avi"),
        picture("order", BLUE),
    ];
    let Some((mut engine, events)) = play(files, 500, false) else {
        return;
    };
    wait(&mut engine, "green", |e| shows(e, GREEN));
    wait(&mut engine, "red", |e| shows(e, RED));
    wait(&mut engine, "blue", |e| shows(e, BLUE));
    wait(&mut engine, "the end", |e| !list(e).1.playing);
    run(&mut engine, 200);
    assert!(shows(&engine, BLUE));
    assert_eq!(list(&engine).0, 3);
    let events: Vec<_> = events.try_iter().collect();
    let ended = Event::PlaylistEnded { input: LIST };
    assert_eq!(events.iter().filter(|&e| *e == ended).count(), 1);
}

#[test]
fn a_looping_list_starts_over() {
    let files = vec![fixture("red.avi"), picture("loop", BLUE)];
    let Some((mut engine, events)) = play(files, 500, true) else {
        return;
    };
    let mut seen = Vec::new();
    wait(&mut engine, "two rounds", |_| {
        seen.extend(items(&events));
        seen.len() >= 4
    });
    assert_eq!(seen[..4], [2, 1, 2, 1]);
    assert!(list(&engine).1.playing);
}

#[test]
fn a_picture_waits_while_the_list_is_paused() {
    let files = vec![picture("pause", GREEN), picture("pause", BLUE)];
    let Some((mut engine, _)) = play(files, 1000, false) else {
        return;
    };
    wait(&mut engine, "green", |e| shows(e, GREEN));
    let set = |engine: &mut Engine, playing| {
        let playback = Playback {
            playing,
            looping: false,
        };
        let input = LIST;
        engine
            .apply(Action::SetPlayback { input, playback })
            .unwrap();
    };
    set(&mut engine, false);
    run(&mut engine, 1500);
    assert_eq!(list(&engine).0, 1);
    set(&mut engine, true);
    wait(&mut engine, "blue", |e| shows(e, BLUE));
}

#[test]
fn broken_files_are_skipped() {
    let files = vec![
        PathBuf::from("/nowhere/a.mp4"),
        PathBuf::from("/nowhere/b.png"),
        picture("broken", BLUE),
    ];
    let Some((mut engine, _)) = play(files, 60_000, true) else {
        return;
    };
    wait(&mut engine, "blue", |e| shows(e, BLUE));
    assert_eq!(list(&engine).0, 3);
    assert!(engine.load_error(LIST).is_none());
}

#[test]
fn a_list_of_broken_files_does_not_spin() {
    let files = (0..3)
        .map(|n| PathBuf::from(format!("/nowhere/{n}.png")))
        .collect();
    let Some((mut engine, events)) = play(files, 500, true) else {
        return;
    };
    let mut seen = Vec::new();
    wait(&mut engine, "one round", |_| {
        seen.extend(items(&events));
        seen.len() >= 3
    });
    run(&mut engine, 1000);
    assert_eq!(items(&events), [] as [usize; 0]);
    assert!(engine.load_error(LIST).is_some());
}

#[test]
fn only_the_last_file_asked_for_is_shown() {
    let files = vec![
        picture("jump", GREEN),
        fixture("red.avi"),
        picture("jump", BLUE),
    ];
    let Some((mut engine, _)) = play(files, 60_000, false) else {
        return;
    };
    for item in [2, 1, 2, 3] {
        engine.apply(Action::SetItem { input: LIST, item }).unwrap();
    }
    wait(&mut engine, "blue", |e| shows(e, BLUE));
    run(&mut engine, 1500);
    assert!(shows(&engine, BLUE));
    assert_eq!(list(&engine).0, 3);
}

#[test]
fn a_sound_file_clears_the_last_picture() {
    let files = vec![picture("sound", GREEN), fixture("tone.wav")];
    let Some((mut engine, _)) = play(files, 60_000, true) else {
        return;
    };
    wait(&mut engine, "green", |e| shows(e, GREEN));
    engine.apply(Action::NextItem { input: LIST }).unwrap();
    wait(&mut engine, "no picture", |e| !shows(e, GREEN));
    assert!(engine.load_error(LIST).is_none());
}
