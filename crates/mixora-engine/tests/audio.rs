#![cfg(feature = "gstreamer")]

use std::path::PathBuf;
use std::time::Duration;

use mixora_core::{
    Action, AudioBus, AudioChannel, AudioOutput, BusDevice, BusSet, BusSettings, Codec, Compressor,
    Equalizer, Event, FrameRate, InputId, InputSource, Playback, Rgba, Show, TransitionKind,
    VideoFormat,
};
use mixora_engine::{AudioMixer, Engine, Level};
use mixora_render::{RenderError, Renderer};

const TONE: InputId = InputId(1);
const LOUD: f32 = -20.0;

fn engine() -> Option<Engine> {
    open(show(), AudioMixer::new(false).unwrap())
}

fn show() -> Show {
    Show::new(VideoFormat {
        width: 32,
        height: 18,
        frame_rate: FrameRate::FPS_60,
    })
    .unwrap()
}

fn open(show: Show, mixer: AudioMixer) -> Option<Engine> {
    let renderer = match Renderer::new(32, 18) {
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
    Some(Engine::with_parts(show, renderer, Some(mixer)).unwrap())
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

fn run(engine: &mut Engine, ms: u64) {
    engine
        .run_for(Duration::from_millis(ms), |_, _| {})
        .unwrap();
}

fn play(name: &str, path: PathBuf, looping: bool) -> Action {
    Action::AddInput {
        name: name.into(),
        source: InputSource::Audio {
            path,
            playback: Playback {
                playing: true,
                looping,
            },
        },
    }
}

/// The loudest a bus gets, as one reading can fall into a gap.
fn bus_peak(engine: &mut Engine, bus: AudioBus, ms: u64) -> f32 {
    let mut most = Level::FLOOR_DB;
    engine
        .run_for(Duration::from_millis(ms), |_, engine| {
            most = most.max(bus_level(engine, bus));
        })
        .unwrap();
    most
}

/// The loudest the tone and the master get, as one reading can fall into a gap.
fn loudest(engine: &mut Engine, ms: u64) -> (f32, f32) {
    let mut most = (Level::FLOOR_DB, Level::FLOOR_DB);
    engine
        .run_for(Duration::from_millis(ms), |_, engine| {
            most.0 = most.0.max(level(engine).peak_db);
            most.1 = most.1.max(engine.meters().master.peak_db);
        })
        .unwrap();
    most
}

#[test]
fn the_fader_moves_both_meters() {
    let Some(mut engine) = engine() else {
        return;
    };
    engine.apply(play("Tone", tone(), true)).unwrap();
    let (input, master) = loudest(&mut engine, 1500);
    assert!(input > LOUD && master > LOUD, "{input} {master}");
    engine
        .apply(Action::SetAudio {
            input: TONE,
            audio: AudioChannel {
                gain_db: -20.0,
                ..AudioChannel::UNITY
            },
        })
        .unwrap();
    let mut now = (input, master);
    let moved = (0..20).any(|_| {
        now = loudest(&mut engine, 500);
        (input - now.0 - 20.0).abs() < 1.0 && (master - now.1 - 20.0).abs() < 1.0
    });
    assert!(moved, "{input} {master} became {now:?}");
}

#[test]
fn removing_the_soloed_input_brings_the_tone_back_in_the_recording() {
    let Some(mut engine) = engine() else {
        return;
    };
    let path = PathBuf::from(env!("CARGO_TARGET_TMPDIR")).join("solo.mov");
    let _ = std::fs::remove_file(&path);
    engine.apply(play("Tone", tone(), true)).unwrap();
    for name in ["Two", "Three", "Four", "Five"] {
        engine
            .apply(Action::AddInput {
                name: name.into(),
                source: InputSource::Color { color: Rgba::BLACK },
            })
            .unwrap();
    }
    let soloed = InputId(2);
    engine
        .apply(Action::SetAudio {
            input: soloed,
            audio: AudioChannel {
                solo: true,
                ..AudioChannel::UNITY
            },
        })
        .unwrap();
    run(&mut engine, 700);
    assert!(engine.meters().master.peak_db <= Level::FLOOR_DB);
    engine
        .apply(Action::StartRecording {
            path: path.clone(),
            codec: Codec::ProRes,
        })
        .unwrap();
    run(&mut engine, 1500);
    engine.apply(Action::RemoveInput { input: soloed }).unwrap();
    let mut levels = Vec::new();
    engine
        .run_for(Duration::from_millis(1500), |_, engine| {
            levels.push(engine.meters().master.peak_db);
        })
        .unwrap();
    // A busy computer can miss single meter readings.
    let loud = levels.iter().filter(|db| **db > LOUD).count();
    assert!(loud > levels.len() / 2, "{levels:?}");
    let events = engine.subscribe();
    drop(engine);
    let saved = events.try_iter().find_map(|event| match event {
        Event::RecordingFinalized { result } => Some(result.error),
        _ => None,
    });
    assert_eq!(saved, Some(None));

    let mut engine = self::engine().unwrap();
    engine.apply(play("Recording", path, false)).unwrap();
    let mut heard = Vec::new();
    engine
        .run_for(Duration::from_millis(4000), |_, engine| {
            heard.push(engine.meters().master.peak_db);
        })
        .unwrap();
    assert_eq!(engine.load_error(TONE).map(ToString::to_string), None);
    let back = heard.iter().position(|db| *db > LOUD).unwrap();
    assert!(back > 60, "tone was recorded during solo, frame {back}");
}

#[test]
fn audio_follows_its_input_on_and_off_program() {
    let Some(mut engine) = engine() else {
        return;
    };
    engine.apply(play("Tone", tone(), true)).unwrap();
    engine
        .apply(Action::SetAudio {
            input: TONE,
            audio: AudioChannel {
                follow_video: true,
                ..AudioChannel::UNITY
            },
        })
        .unwrap();
    run(&mut engine, 1000);
    assert!(level(&engine).peak_db <= Level::FLOOR_DB, "off air");

    engine
        .apply(Action::QuickPlay {
            input: TONE,
            kind: TransitionKind::Fade,
            duration_ms: 1600,
        })
        .unwrap();
    run(&mut engine, 800);
    let half = level(&engine).peak_db;
    run(&mut engine, 1300);
    let full = level(&engine).peak_db;
    assert!(full > LOUD, "on air: {full}");
    assert!((3.0..15.0).contains(&(full - half)), "{half} then {full}");

    engine
        .apply(Action::AddInput {
            name: "Black".into(),
            source: InputSource::Color { color: Rgba::BLACK },
        })
        .unwrap();
    engine
        .apply(Action::SetProgram { input: InputId(2) })
        .unwrap();
    run(&mut engine, 500);
    assert!(level(&engine).peak_db <= Level::FLOOR_DB, "cut away");
}

#[test]
fn equalizer_gate_and_compressor_shape_the_sound() {
    let Some(mut engine) = engine() else {
        return;
    };
    engine.apply(play("Tone", tone(), true)).unwrap();
    run(&mut engine, 1000);
    let plain = level(&engine).peak_db;
    let mut heard = |audio| {
        engine
            .apply(Action::SetAudio { input: TONE, audio })
            .unwrap();
        run(&mut engine, 1200);
        level(&engine).peak_db
    };

    let quieter = heard(AudioChannel {
        eq: Equalizer {
            low_db: -12.0,
            mid_db: -12.0,
            high_db: -12.0,
        },
        ..AudioChannel::UNITY
    });
    // 440 Hz lies between two bands, so it is only partly cut.
    assert!(
        (plain - quieter - 4.75).abs() < 0.5,
        "{plain} then {quieter}"
    );

    let gated = heard(AudioChannel {
        gate_db: Some(0.0),
        ..AudioChannel::UNITY
    });
    assert!(gated < -80.0, "{gated}");

    let squeezed = heard(AudioChannel {
        compressor: Some(Compressor {
            threshold_db: plain - 12.0,
            ratio: 4.0,
            makeup_db: 0.0,
        }),
        ..AudioChannel::UNITY
    });
    assert!(
        (plain - squeezed - 9.0).abs() < 1.5,
        "{plain} then {squeezed}"
    );

    let back = heard(AudioChannel::UNITY);
    assert!((back - plain).abs() < 0.5, "{plain} then {back}");
}

fn bus_level(engine: &Engine, bus: AudioBus) -> f32 {
    let meters = engine.meters();
    let level = meters.buses.iter().find(|(b, _)| *b == bus).unwrap().1;
    level.peak_db
}

fn set_bus(bus: AudioBus, gain_db: f32, muted: bool, device: BusDevice) -> Action {
    Action::SetBus {
        bus,
        settings: BusSettings {
            gain_db,
            muted,
            device,
            ..BusSettings::default()
        },
    }
}

/// Takes the tone off the master and puts it on bus A.
fn only_on_a() -> Action {
    Action::SetAudio {
        input: TONE,
        audio: AudioChannel {
            buses: BusSet::NONE.with(AudioBus::A, true),
            ..AudioChannel::UNITY
        },
    }
}

#[test]
fn an_input_is_heard_only_on_its_buses() {
    let Some(mut engine) = engine() else {
        return;
    };
    engine.apply(play("Tone", tone(), true)).unwrap();
    engine.apply(only_on_a()).unwrap();
    run(&mut engine, 1000);
    let plain = bus_peak(&mut engine, AudioBus::A, 1000);
    assert!(plain > LOUD, "{plain}");
    assert!(bus_level(&engine, AudioBus::B) <= Level::FLOOR_DB);
    assert!(engine.meters().master.peak_db <= Level::FLOOR_DB);

    engine
        .apply(set_bus(AudioBus::Master, 0.0, true, BusDevice::Auto))
        .unwrap();
    engine
        .apply(set_bus(AudioBus::A, -20.0, false, BusDevice::Auto))
        .unwrap();
    run(&mut engine, 1000);
    let quieter = bus_peak(&mut engine, AudioBus::A, 500);
    assert!(
        (plain - quieter - 20.0).abs() < 1.0,
        "{plain} then {quieter}"
    );

    engine
        .apply(set_bus(AudioBus::A, 0.0, true, BusDevice::Auto))
        .unwrap();
    run(&mut engine, 1000);
    assert!(bus_level(&engine, AudioBus::A) <= Level::FLOOR_DB);
}

#[test]
fn a_bus_leaves_out_one_input() {
    let Some(mut engine) = engine() else {
        return;
    };
    let without = |input| Action::SetBus {
        bus: AudioBus::B,
        settings: BusSettings {
            without: Some(input),
            ..BusSettings::default()
        },
    };
    let source = InputSource::Color { color: Rgba::BLACK };
    engine.apply(play("Tone", tone(), true)).unwrap();
    let name = "Caller".into();
    engine.apply(Action::AddInput { name, source }).unwrap();
    let caller = engine.show().inputs().last().unwrap().id;
    engine.apply(without(caller)).unwrap();
    let others = bus_peak(&mut engine, AudioBus::B, 2000);
    assert!(others > LOUD, "{others}");

    engine.apply(without(TONE)).unwrap();
    run(&mut engine, 1000);
    assert!(bus_level(&engine, AudioBus::B) <= Level::FLOOR_DB);
    assert!(loudest(&mut engine, 500).1 > LOUD);
}

#[test]
fn an_input_is_recorded_as_it_came_in() {
    let Some(mut engine) = engine() else {
        return;
    };
    let path = PathBuf::from(env!("CARGO_TARGET_TMPDIR")).join("input.mov");
    let _ = std::fs::remove_file(&path);
    engine.apply(play("Tone", tone(), true)).unwrap();
    let full = loudest(&mut engine, 1500).0;
    engine
        .apply(Action::SetAudio {
            input: TONE,
            audio: AudioChannel {
                muted: true,
                gain_db: -30.0,
                ..AudioChannel::UNITY
            },
        })
        .unwrap();
    engine
        .apply(Action::StartInputRecording {
            input: TONE,
            path: path.clone(),
            codec: Codec::ProRes,
        })
        .unwrap();
    run(&mut engine, 2500);
    drop(engine);

    let mut engine = self::engine().unwrap();
    engine.apply(play("Recording", path, false)).unwrap();
    let heard = loudest(&mut engine, 2500).1;
    assert!((full - heard).abs() < 1.5, "{full} then {heard}");
}

#[test]
fn a_recording_uses_the_bus_the_show_picked() {
    let mut show = show();
    show.apply(Action::SetOutputBus {
        output: AudioOutput::Recording,
        bus: AudioBus::A.into(),
    })
    .unwrap();
    show.apply(set_bus(AudioBus::A, -20.0, false, BusDevice::Auto))
        .unwrap();
    let show = Show::from_show_file(&show.to_show_file()).unwrap();
    let Some(mut engine) = open(show, AudioMixer::new(false).unwrap()) else {
        return;
    };
    let path = PathBuf::from(env!("CARGO_TARGET_TMPDIR")).join("bus.mov");
    let _ = std::fs::remove_file(&path);
    engine.apply(play("Tone", tone(), true)).unwrap();
    run(&mut engine, 1000);
    let full = level(&engine).peak_db;
    engine.apply(only_on_a()).unwrap();
    run(&mut engine, 1000);
    engine
        .apply(Action::StartRecording {
            path: path.clone(),
            codec: Codec::ProRes,
        })
        .unwrap();
    run(&mut engine, 2000);
    drop(engine);

    let mut engine = self::engine().unwrap();
    engine.apply(play("Recording", path, false)).unwrap();
    let mut heard = f32::MIN;
    engine
        .run_for(Duration::from_millis(2000), |_, engine| {
            heard = heard.max(engine.meters().master.peak_db);
        })
        .unwrap();
    assert!((full - heard - 20.0).abs() < 1.5, "{full} then {heard}");
}

#[test]
fn a_missing_sound_device_is_reported_and_the_mix_goes_on() {
    let mut show = show();
    show.apply(set_bus(AudioBus::Master, 0.0, false, BusDevice::Off))
        .unwrap();
    let Some(mut engine) = open(show, AudioMixer::new(true).unwrap()) else {
        return;
    };
    let events = engine.subscribe();
    let wait_for = |engine: &mut Engine, wanted: fn(&Event) -> bool| {
        (0..100).any(|_| {
            run(engine, 100);
            events.try_iter().any(|e| wanted(&e))
        })
    };
    engine.apply(play("Tone", tone(), true)).unwrap();
    engine.apply(only_on_a()).unwrap();
    let missing = BusDevice::Named("No such device".into());
    engine
        .apply(set_bus(AudioBus::A, 0.0, false, missing))
        .unwrap();
    assert!(wait_for(&mut engine, |e| matches!(
        e,
        Event::BusFailed {
            bus: AudioBus::A,
            ..
        }
    )));
    assert!(bus_peak(&mut engine, AudioBus::A, 1500) > LOUD);

    engine
        .apply(set_bus(AudioBus::A, 0.0, false, BusDevice::Off))
        .unwrap();
    assert!(wait_for(&mut engine, |e| matches!(
        e,
        Event::BusRecovered { bus: AudioBus::A }
    )));
}

#[test]
fn loudness_is_measured_on_every_bus_and_starts_again_on_reset() {
    let Some(mut engine) = engine() else {
        return;
    };
    let loudness = |engine: &Engine, bus: AudioBus| {
        let meters = engine.meters();
        meters.loudness.iter().find(|(b, _)| *b == bus).unwrap().1
    };
    engine.apply(play("Tone", tone(), true)).unwrap();
    let audio = AudioChannel {
        buses: BusSet::MASTER.with(AudioBus::A, true),
        ..AudioChannel::UNITY
    };
    let input = TONE;
    engine.apply(Action::SetAudio { input, audio }).unwrap();
    engine
        .apply(set_bus(AudioBus::A, -10.0, false, BusDevice::Off))
        .unwrap();
    run(&mut engine, 4000);
    let master = loudness(&engine, AudioBus::Master);
    let integrated = master.integrated.unwrap();
    // A sine played by both speakers reads its peak level, less a little at 440 Hz.
    let peak = engine.meters().master.peak_db;
    assert!((integrated - peak).abs() < 1.5, "{master:?} at {peak}");
    assert!(
        (master.short_term.unwrap() - integrated).abs() < 1.0,
        "{master:?}"
    );
    let quieter = loudness(&engine, AudioBus::A).integrated.unwrap();
    assert!((integrated - quieter - 10.0).abs() < 1.0, "{quieter}");
    assert_eq!(loudness(&engine, AudioBus::B).integrated, None);

    engine
        .apply(set_bus(AudioBus::Master, -20.0, false, BusDevice::Off))
        .unwrap();
    run(&mut engine, 500);
    let bus = AudioBus::Master;
    let events = engine.apply(Action::ResetLoudness { bus }).unwrap();
    assert_eq!(events, [Event::LoudnessReset { bus }]);
    run(&mut engine, 2000);
    let after = loudness(&engine, bus);
    assert!(
        (integrated - after.integrated.unwrap() - 20.0).abs() < 1.0,
        "{after:?}"
    );
    // A machine that stalls adds clicks, which only the peak notices.
    assert!(
        (master.true_peak_db.unwrap() - after.true_peak_db.unwrap() - 20.0).abs() < 3.0,
        "{master:?} then {after:?}"
    );
    assert!((loudness(&engine, AudioBus::A).integrated.unwrap() - quieter).abs() < 0.5);
}
