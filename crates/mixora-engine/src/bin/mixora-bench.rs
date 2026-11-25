//! Runs the engine on test inputs and reports frame timing.
//! Exits non-zero if any frame was dropped.

use std::process::ExitCode;
use std::time::Duration;

use clap::Parser;
use mixora_core::{
    Action, FrameRate, InputId, InputSource, Rgba, Show, TestPattern, TransitionKind, VideoFormat,
};
use mixora_engine::Engine;

#[derive(Debug, Parser)]
#[command(about = "Measure real-time rendering of the Mixora engine")]
struct Args {
    /// How long to run.
    #[arg(long, default_value_t = 10)]
    seconds: u64,
    #[arg(long, default_value_t = 1920)]
    width: u32,
    #[arg(long, default_value_t = 1080)]
    height: u32,
    /// Frame rate: 25, 29.97, 30, 50, 59.94 or 60.
    #[arg(long, default_value = "60", value_parser = parse_rate)]
    fps: FrameRate,
    /// Seconds between automatic fades, to exercise blending.
    #[arg(long, default_value_t = 2)]
    fade_every: u64,
}

fn parse_rate(text: &str) -> Result<FrameRate, String> {
    match text {
        "25" => Ok(FrameRate::FPS_25),
        "29.97" => Ok(FrameRate::FPS_29_97),
        "30" => Ok(FrameRate::FPS_30),
        "50" => Ok(FrameRate::FPS_50),
        "59.94" => Ok(FrameRate::FPS_59_94),
        "60" => Ok(FrameRate::FPS_60),
        _ => Err(format!("unsupported frame rate {text}")),
    }
}

fn setup(format: VideoFormat) -> Result<Show, String> {
    let mut show = Show::new(format).map_err(|e| e.to_string())?;
    let actions = [
        Action::AddInput {
            name: "Bars".into(),
            source: InputSource::TestPattern {
                pattern: TestPattern::ColorBars,
            },
        },
        Action::AddInput {
            name: "Blue".into(),
            source: InputSource::Color {
                color: Rgba([20, 40, 160, 255]),
            },
        },
        Action::SetProgram { input: InputId(1) },
        Action::SetPreview { input: InputId(2) },
    ];
    for action in actions {
        show.apply(action).map_err(|e| e.to_string())?;
    }
    Ok(show)
}

fn main() -> ExitCode {
    let args = Args::parse();
    let format = VideoFormat {
        width: args.width,
        height: args.height,
        frame_rate: args.fps,
    };
    let show = match setup(format) {
        Ok(show) => show,
        Err(e) => {
            eprintln!("error: {e}");
            return ExitCode::FAILURE;
        }
    };
    let mut engine = match Engine::new(show) {
        Ok(engine) => engine,
        Err(e) => {
            eprintln!("error: {e}");
            return ExitCode::FAILURE;
        }
    };

    let rate = args.fps;
    let fade_frames = u64::from(rate.frames_for_millis(1000)) * args.fade_every.max(1);
    println!(
        "{}x{} @ {:.2} fps on {} for {}s",
        args.width,
        args.height,
        rate.as_f64(),
        engine.renderer().backend(),
        args.seconds
    );
    let result = engine.run_for(Duration::from_secs(args.seconds), |frame, engine| {
        if frame > 0 && frame % fade_frames == 0 {
            let _ = engine.apply(Action::Transition {
                kind: TransitionKind::Fade,
                duration_ms: 500,
            });
        }
    });
    match result {
        Ok(stats) => {
            println!("{stats}");
            if stats.dropped == 0 {
                ExitCode::SUCCESS
            } else {
                ExitCode::FAILURE
            }
        }
        Err(e) => {
            eprintln!("error: {e}");
            ExitCode::FAILURE
        }
    }
}
