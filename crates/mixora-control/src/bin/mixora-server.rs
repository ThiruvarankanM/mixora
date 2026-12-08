//! Headless Mixora: runs the engine and serves the control API.

use std::error::Error;
use std::net::SocketAddr;
use std::path::PathBuf;
use std::process::ExitCode;

use clap::Parser;
use mixora_core::{Show, VideoFormat};
use mixora_engine::Engine;

#[derive(Parser)]
#[command(version, about)]
struct Args {
    /// Show file to open. Without one, an empty 1080p60 show is used.
    #[arg(long)]
    show: Option<PathBuf>,
    /// Address to serve the API on. Use 0.0.0.0:8088 to allow other machines.
    #[arg(long, default_value = "127.0.0.1:8088")]
    listen: SocketAddr,
    /// Password every client must send. Required when listening beyond this machine.
    #[arg(long, env = "MIXORA_PASSWORD", hide_env_values = true)]
    password: Option<String>,
}

#[tokio::main]
async fn main() -> ExitCode {
    match run(Args::parse()).await {
        Ok(()) => ExitCode::SUCCESS,
        Err(e) => {
            eprintln!("error: {e}");
            ExitCode::FAILURE
        }
    }
}

async fn run(args: Args) -> Result<(), Box<dyn Error>> {
    if args.password.is_none() && !args.listen.ip().is_loopback() {
        return Err("set MIXORA_PASSWORD or --password to listen beyond this machine".into());
    }
    let show = match &args.show {
        Some(path) => Show::from_show_file(&std::fs::read_to_string(path)?)?,
        None => Show::new(VideoFormat::default())?,
    };
    let engine = Engine::spawn(show)?;
    let app = mixora_control::router(engine.controller(), args.password)?;
    let listener = tokio::net::TcpListener::bind(args.listen).await?;
    println!("Mixora API on ws://{}/api/v1/ws", listener.local_addr()?);
    axum::serve(listener, app)
        .with_graceful_shutdown(async {
            let _ = tokio::signal::ctrl_c().await;
        })
        .await?;
    let stats = tokio::task::spawn_blocking(move || engine.stop()).await??;
    println!("{stats}");
    Ok(())
}
