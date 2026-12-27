//! Headless Mixora: runs the engine and serves the control API.

use std::error::Error;
use std::net::{IpAddr, SocketAddr, SocketAddrV4};
use std::path::PathBuf;
use std::process::ExitCode;

use clap::Parser;
use mixora_control::{
    Access, Desk, GuestOptions, GuestServer, Midi, MidiMap, Osc, OscOptions, ScriptRunner,
    TallyLights, TallyOptions, TslVersion, file,
};
use mixora_core::{Show, VideoFormat};
use mixora_engine::Engine;

#[derive(Parser)]
#[command(version, about)]
struct Args {
    /// Show file to open, and to save to from the browser. A new one starts as an empty 1080p60 show.
    #[arg(long)]
    show: Option<PathBuf>,
    /// Address to serve the API on. Use 0.0.0.0:8088 to allow other machines.
    #[arg(long, default_value = "127.0.0.1:8088")]
    listen: SocketAddr,
    /// Also serve the API over plain TCP on this address, one JSON message per line.
    #[arg(long)]
    listen_tcp: Option<SocketAddr>,
    /// Also answer controllers made for vMix on this address of this computer, such as 127.0.0.1:8099.
    #[arg(long)]
    listen_compat: Option<SocketAddr>,
    /// Also answer OSC controllers on this address over UDP, such as 127.0.0.1:8000.
    #[arg(long)]
    listen_osc: Option<SocketAddr>,
    /// Address of another device that may send OSC. Can be given more than once.
    #[arg(long, requires = "listen_osc")]
    osc_from: Vec<IpAddr>,
    /// Send tally to lights and displays at this address over UDP, such as 192.168.1.50:8900. Can be given more than once.
    #[arg(long)]
    tally_to: Vec<SocketAddr>,
    /// Version of the TSL UMD protocol to send tally with: 3.1 or 5.
    #[arg(long, default_value = "3.1", requires = "tally_to")]
    tally_version: TslVersion,
    /// Let guests join from a browser at this address, such as 0.0.0.0:8443. Needs UDP as well as TCP.
    #[arg(long)]
    guests: Option<SocketAddrV4>,
    /// Name or address guests reach this computer at from the Internet.
    #[arg(long, requires = "guests")]
    guest_host: Option<String>,
    /// Folder for the certificate of the guest page. Defaults to the settings folder.
    #[arg(long, requires = "guests")]
    guest_folder: Option<PathBuf>,
    /// Folder with plugins. Defaults to `plugins` in the settings folder.
    #[arg(long)]
    plugins: Option<PathBuf>,
    /// JSON file that says what the pads and faders of MIDI controllers do.
    #[arg(long)]
    midi: Option<PathBuf>,
    /// Password every client must send. Required when listening beyond this machine.
    #[arg(long, env = "MIXORA_PASSWORD", hide_env_values = true)]
    password: Option<String>,
    /// JSON file with the name, password and role of each operator.
    #[arg(long)]
    users: Option<PathBuf>,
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
    let access = Access::new(args.password, args.users.as_deref())?;
    mixora_control::validate_listener(args.listen, &access)?;
    if let Some(address) = args.listen_tcp {
        mixora_control::validate_listener(address, &access)?;
    }
    if let Some(address) = args.listen_compat {
        mixora_control::validate_compat(address)?;
    }
    let midi = args.midi.as_ref().map(|path| {
        MidiMap::load(path).map_err(|e| format!("could not load {}: {e}", path.display()))
    });
    let midi = midi.transpose()?;
    let show = match &args.show {
        Some(path) if path.try_exists()? => {
            file::read(path).map_err(|e| format!("could not open {}: {e}", path.display()))?
        }
        Some(path) => {
            println!(
                "{} does not exist yet, so the show is empty",
                path.display()
            );
            Show::new(VideoFormat::default())?
        }
        None => Show::new(VideoFormat::default())?,
    };
    #[cfg(feature = "gstreamer")]
    let audio = Some(mixora_engine::AudioMixer::new(false)?);
    #[cfg(not(feature = "gstreamer"))]
    let audio = None;
    let engine = Engine::with_audio(show, audio)?.program_only().start();
    let midi = midi.map(|map| Midi::start(map, engine.controller()));
    let midi = midi.transpose()?;
    let osc = args.listen_osc.map(|address| {
        let from = args.osc_from;
        Osc::start(OscOptions { address, from }, engine.controller())
            .map_err(|e| format!("OSC cannot start: {e}"))
    });
    let osc = osc.transpose()?;
    if let Some(osc) = &osc {
        println!("OSC on udp://{}", osc.address());
    }
    let tally = TallyOptions {
        to: args.tally_to,
        version: args.tally_version,
    };
    let tally = TallyLights::start(tally, engine.controller())
        .map_err(|e| format!("tally cannot start: {e}"))?;
    let scripts =
        ScriptRunner::start(engine.controller()).map_err(|e| format!("scripts cannot run: {e}"))?;
    let mut desk = Desk::new(engine.controller(), access)?;
    if let Some(path) = args.show {
        desk = desk.saving_to(path);
    }
    if let Some(folder) = args.plugins {
        desk = desk.plugins_in(folder);
    }
    if let Some(address) = args.listen_tcp {
        let listener = tokio::net::TcpListener::bind(address).await?;
        println!("Mixora API on tcp://{}", listener.local_addr()?);
        tokio::spawn(desk.clone().serve_tcp(listener));
    }
    if let Some(address) = args.listen_compat {
        let listener = tokio::net::TcpListener::bind(address).await?;
        println!("vMix-compatible API on tcp://{}", listener.local_addr()?);
        tokio::spawn(desk.clone().serve_compat(listener));
    }
    let guests = args.guests.map(|address| {
        let folder = args.guest_folder.or_else(mixora_control::settings_folder);
        let options = GuestOptions {
            address,
            host: args.guest_host,
            folder: folder.unwrap_or_default(),
        };
        GuestServer::start(options, engine.controller())
            .map_err(|e| format!("guests cannot join: {e}"))
    });
    let guests = guests.transpose()?;
    if let Some(guests) = &guests {
        println!("Guests join at {}", guests.link("<key>"));
    }
    let listener = tokio::net::TcpListener::bind(args.listen).await?;
    println!("Mixora API on ws://{}/api/v1/ws", listener.local_addr()?);
    axum::serve(listener, desk.router())
        .with_graceful_shutdown(asked_to_stop())
        .await?;
    drop((midi, osc, tally, scripts, guests));
    let stats = tokio::task::spawn_blocking(move || engine.stop()).await??;
    println!("{stats}");
    Ok(())
}

/// Waits for Ctrl+C or, where there is one, the stop signal of a service manager.
async fn asked_to_stop() {
    let interrupted = tokio::signal::ctrl_c();
    #[cfg(unix)]
    {
        use tokio::signal::unix::{SignalKind, signal};
        if let Ok(mut terminated) = signal(SignalKind::terminate()) {
            tokio::select! {
                _ = interrupted => {}
                _ = terminated.recv() => {}
            }
            return;
        }
    }
    let _ = interrupted.await;
}
