use std::ops::ControlFlow;
use std::path::PathBuf;
use std::time::Duration;

use mixora_core::{Action, Event, FrameRate, InputId, InputSource, Rgba, Show, VideoFormat};
use mixora_engine::Engine;
use mixora_render::RenderError;

const RED: [u8; 3] = [255, 0, 0];
const BLUE: [u8; 3] = [0, 0, 255];

// 50 pixels wide, so the GPU pads every row.
fn engine() -> Option<Engine> {
    let mut show = Show::new(VideoFormat {
        width: 50,
        height: 20,
        frame_rate: FrameRate::FPS_60,
    })
    .unwrap();
    for [r, g, b] in [RED, BLUE] {
        show.apply(Action::AddInput {
            name: "Colour".into(),
            source: InputSource::Color {
                color: Rgba([r, g, b, 255]),
            },
        })
        .unwrap();
    }
    show.apply(Action::SetProgram { input: InputId(1) })
        .unwrap();
    show.apply(Action::SetPreview { input: InputId(2) })
        .unwrap();
    match Engine::new(show) {
        Ok(engine) => Some(engine),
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

fn out(name: &str) -> PathBuf {
    let path = PathBuf::from(env!("CARGO_TARGET_TMPDIR")).join(name);
    let _ = std::fs::remove_file(&path);
    path
}

fn assert_filled(path: &PathBuf, color: [u8; 3]) {
    let picture = image::open(path).unwrap().into_rgb8();
    assert_eq!(picture.dimensions(), (50, 20));
    assert!(picture.pixels().all(|p| p.0 == color), "{}", path.display());
}

#[test]
fn a_snapshot_holds_the_frame_it_was_asked_on() {
    for program_only in [false, true] {
        let Some(mut engine) = engine() else {
            return;
        };
        if program_only {
            engine = engine.program_only();
        }
        let (before, after) = (out("before-cut.png"), out("after-cut.png"));
        let events = engine.subscribe();
        let mut saved = Vec::new();
        engine
            .run(|frame, engine| {
                match frame {
                    0 => drop(engine.apply(Action::Snapshot {
                        path: before.clone(),
                    })),
                    1.. if engine.show().program() == Some(InputId(1)) => {
                        engine.apply(Action::Cut).unwrap();
                        let path = after.clone();
                        engine.apply(Action::Snapshot { path }).unwrap();
                    }
                    _ => {}
                }
                saved.extend(events.try_iter().filter_map(|event| match event {
                    Event::SnapshotSaved { path } => Some(path),
                    Event::SnapshotFailed { error, .. } => panic!("{error}"),
                    _ => None,
                }));
                if saved.len() == 2 || frame > 600 {
                    ControlFlow::Break(())
                } else {
                    ControlFlow::Continue(())
                }
            })
            .unwrap();
        saved.sort();
        assert_eq!(saved, [after.clone(), before.clone()]);
        assert_filled(&before, RED);
        assert_filled(&after, BLUE);
    }
}

#[test]
fn a_snapshot_that_cannot_be_written_says_why() {
    let Some(mut engine) = engine() else {
        return;
    };
    let events = engine.subscribe();
    let bad = out("no-such-folder").join("still.png");
    let good = out("still-saved.png");
    for path in [&bad, &good] {
        engine
            .apply(Action::Snapshot { path: path.clone() })
            .unwrap();
    }
    engine
        .run_for(Duration::from_millis(50), |_, _| {})
        .unwrap();
    drop(engine);
    let events: Vec<_> = events.try_iter().collect();
    assert!(
        events
            .iter()
            .any(|e| matches!(e, Event::SnapshotFailed { path, error } if *path == bad && !error.is_empty())),
        "{events:?}"
    );
    assert!(events.contains(&Event::SnapshotSaved { path: good.clone() }));
    assert_filled(&good, RED);
}
