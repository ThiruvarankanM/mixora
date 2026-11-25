//! Repository automation. Run with `cargo xtask <command>`.

mod checklist;
mod scoreboard;

use std::fs;
use std::path::PathBuf;
use std::process::ExitCode;

use clap::{Parser, Subcommand};

#[derive(Debug, Parser)]
struct Cli {
    #[command(subcommand)]
    command: Command,
}

#[derive(Debug, Subcommand)]
enum Command {
    /// Regenerate docs/SCOREBOARD.md from checklist/features.yaml.
    Scoreboard {
        /// Fail instead of writing if the scoreboard is out of date.
        #[arg(long)]
        check: bool,
    },
}

fn root() -> PathBuf {
    PathBuf::from(env!("CARGO_MANIFEST_DIR"))
        .parent()
        .expect("xtask lives inside the workspace")
        .to_path_buf()
}

fn scoreboard(check: bool) -> Result<(), String> {
    let root = root();
    let source = root.join("checklist/features.yaml");
    let target = root.join("docs/SCOREBOARD.md");
    let text = fs::read_to_string(&source).map_err(|e| format!("{}: {e}", source.display()))?;
    let list =
        checklist::Checklist::parse(&text).map_err(|e| format!("{}: {e}", source.display()))?;
    let rendered = scoreboard::render(&list);

    if check {
        let current = fs::read_to_string(&target).unwrap_or_default();
        if current != rendered {
            return Err("docs/SCOREBOARD.md is out of date; run `cargo xtask scoreboard`".into());
        }
        println!("scoreboard is up to date");
    } else {
        fs::write(&target, rendered).map_err(|e| format!("{}: {e}", target.display()))?;
        println!("wrote {}", target.display());
    }
    Ok(())
}

fn main() -> ExitCode {
    let result = match Cli::parse().command {
        Command::Scoreboard { check } => scoreboard(check),
    };
    match result {
        Ok(()) => ExitCode::SUCCESS,
        Err(e) => {
            eprintln!("error: {e}");
            ExitCode::FAILURE
        }
    }
}
