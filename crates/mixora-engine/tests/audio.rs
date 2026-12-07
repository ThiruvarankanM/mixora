#![cfg(feature = "gstreamer")]

use std::path::PathBuf;
use std::time::Duration;

use mixora_core::{
    Action, AudioChannel, FrameRate, InputId, InputSource, Playback, Show, VideoFormat,
};
use mixora_engine::{AudioMixer, Engine, Level};
use mixora_render::{RenderError, Renderer};

const TONE: InputId = InputId(1);
const LOUD: f32 = -20.0;

fn engine() -> Option<Engine> {
    let show = Show::new(VideoFormat {
        width: 32,
        height: 18,
        frame_rate: FrameRate::FPS_60,
    })
    .unwrap();
    let renderer = match Renderer::new(32, 18) {
        Ok(renderer) => renderer,
        Err(RenderError::NoAdapter(e)) => {
            eprintln!("skipping GPU test: {e}");
            return None;
        }
        Err(e) => panic!("{e}"),
    };
    Some(Engine::with_parts(show, renderer, Some(AudioMixer::new(false).unwrap())).unwrap())
}

fn level(engine: &Engine) -> Level {
    engine.meters().inputs[0].1
}

/// One second of sine tone, 8 kHz mono.
fn tone() -> PathBuf {
    PathBuf::from(env!("CARGO_MANIFEST_DIR")).join("tests/fixtures/tone.wav")
}

#[test]
fn audio_file_is_metered_and_follows_mute() {
    let Some(mut engine) = engine() else {
        return;
    };
    engine
        .apply(Action::AddInput {
            name: "Tone".into(),
            source: InputSource::Audio {
                path: tone(),
                playback: Playback {
                    playing: true,
                    looping: true,
                },
            },
        })
        .unwrap();
    engine
        .run_for(Duration::from_millis(1000), |_, _| {})
        .unwrap();
    assert!(
        engine.load_error(TONE).is_none(),
        "{:?}",
        engine.load_error(TONE)
    );
    assert!(level(&engine).peak_db > LOUD, "{:?}", engine.meters());
    assert!(
        engine.meters().master.peak_db > LOUD,
        "{:?}",
        engine.meters()
    );

    engine
        .apply(Action::SetAudio {
            input: TONE,
            audio: AudioChannel {
                muted: true,
                ..AudioChannel::UNITY
            },
        })
        .unwrap();
    engine
        .run_for(Duration::from_millis(500), |_, _| {})
        .unwrap();
    assert!(
        level(&engine).peak_db <= Level::FLOOR_DB,
        "{:?}",
        engine.meters()
    );
}
