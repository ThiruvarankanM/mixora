//! Mixora desktop app.

mod app;
mod keymap;
mod link;
mod session;

use std::path::PathBuf;
use std::process::ExitCode;

use clap::Parser;
use eframe::egui;
use mixora_core::{Action, InputSource, Show, TestPattern, VideoFormat};

#[derive(Parser)]
#[command(version, about)]
struct Args {
    /// Show file to open. Without one, a 1080p60 show with color bars is used.
    show: Option<PathBuf>,
}

fn main() -> ExitCode {
    let args = Args::parse();
    let show = match load(args.show.as_ref()) {
        Ok(show) => show,
        Err(e) => {
            eprintln!("error: {e}");
            return ExitCode::FAILURE;
        }
    };
    let options = eframe::NativeOptions {
        viewport: egui::ViewportBuilder::default()
            .with_title("Mixora")
            .with_inner_size([1280.0, 800.0])
            .with_min_inner_size([800.0, 500.0]),
        ..Default::default()
    };
    let result = eframe::run_native(
        "Mixora",
        options,
        Box::new(|cc| Ok(Box::new(app::App::new(cc, show, args.show)?))),
    );
    match result {
        Ok(()) => ExitCode::SUCCESS,
        Err(e) => {
            eprintln!("error: {e}");
            ExitCode::FAILURE
        }
    }
}

fn load(path: Option<&PathBuf>) -> Result<Show, Box<dyn std::error::Error>> {
    if let Some(path) = path {
        return Ok(Show::from_show_file(&std::fs::read_to_string(path)?)?);
    }
    let mut show = Show::new(VideoFormat::default())?;
    show.apply(Action::AddInput {
        name: "Color Bars".into(),
        source: InputSource::TestPattern {
            pattern: TestPattern::ColorBars,
        },
    })?;
    show.apply(Action::AddInput {
        name: "Black".into(),
        source: InputSource::Color {
            color: mixora_core::Rgba::BLACK,
        },
    })?;
    Ok(show)
}
