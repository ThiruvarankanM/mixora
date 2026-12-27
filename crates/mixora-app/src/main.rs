//! Mixora desktop app.

// Release builds on Windows open no console window behind the app.
#![cfg_attr(all(windows, not(debug_assertions)), windows_subsystem = "windows")]

mod app;
mod automation;
mod blocks;
mod buses;
mod custom;
mod data;
mod graphic;
mod guests;
mod instant;
mod keymap;
mod layout;
mod link;
mod missing;
mod mixes;
mod motion;
mod new_show;
mod playlist;
mod plugins;
mod ptz;
mod rundown;
mod schedule;
mod scopes;
mod screens;
mod scripts;
mod session;
mod shots;
mod sources;
mod stinger;
mod variables;
mod virtual_set;
#[cfg(test)]
mod window;

use std::path::PathBuf;
use std::process::ExitCode;
use std::sync::Arc;

use clap::Parser;
use eframe::{egui, egui_wgpu, wgpu};
use mixora_control::{Access, GuestOptions, MidiMap, OscOptions, TallyOptions, TslVersion};
use mixora_core::{Action, Show, Template, VideoFormat};

#[derive(Parser)]
#[command(version, about)]
struct Args {
    /// Show file to open. Without one, a 1080p60 show with color bars is used.
    show: Option<PathBuf>,
    /// Serve the browser remote for this show. Set `MIXORA_PASSWORD` for LAN access.
    #[arg(long)]
    listen: Option<std::net::SocketAddr>,
    /// Also serve the API over plain TCP on this address, with `--listen`.
    #[arg(long, requires = "listen")]
    listen_tcp: Option<std::net::SocketAddr>,
    /// Also answer controllers made for vMix, such as on 127.0.0.1:8099, with `--listen`.
    #[arg(long, requires = "listen")]
    listen_compat: Option<std::net::SocketAddr>,
    /// Also answer OSC controllers on this address over UDP, such as 127.0.0.1:8000.
    #[arg(long)]
    listen_osc: Option<std::net::SocketAddr>,
    /// Address of another device that may send OSC. Can be given more than once.
    #[arg(long, requires = "listen_osc")]
    osc_from: Vec<std::net::IpAddr>,
    /// Send tally to lights and displays at this address over UDP, such as 192.168.1.50:8900. Can be given more than once.
    #[arg(long)]
    tally_to: Vec<std::net::SocketAddr>,
    /// Version of the TSL UMD protocol to send tally with: 3.1 or 5.
    #[arg(long, default_value = "3.1", requires = "tally_to")]
    tally_version: TslVersion,
    /// Where guests join from a browser while the show has guest inputs, over TCP and UDP.
    #[arg(long, default_value = "0.0.0.0:8443")]
    guests: std::net::SocketAddrV4,
    /// Name or address guests reach this computer at from the Internet.
    #[arg(long)]
    guest_host: Option<String>,
    /// JSON file with the name, password and role of each operator, with `--listen`.
    #[arg(long, requires = "listen")]
    users: Option<PathBuf>,
    /// JSON keyboard bindings for show actions.
    #[arg(long)]
    shortcuts: Option<PathBuf>,
    /// Start with this saved window layout.
    #[arg(long)]
    layout: Option<String>,
    /// JSON file that says what the pads and faders of MIDI controllers do.
    #[arg(long)]
    midi: Option<PathBuf>,
    /// Folder with plugins. Defaults to `plugins` in the settings folder.
    #[arg(long)]
    plugins: Option<PathBuf>,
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
    let shortcuts = match args.shortcuts {
        Some(path) => match keymap::load(&path) {
            Ok(bindings) => bindings,
            Err(error) => {
                eprintln!("Could not load {}: {error}", path.display());
                return ExitCode::FAILURE;
            }
        },
        None => Vec::new(),
    };
    let midi = match args.midi.map(|path| (MidiMap::load(&path), path)) {
        Some((Ok(map), _)) => Some(map),
        Some((Err(error), path)) => {
            eprintln!("Could not load {}: {error}", path.display());
            return ExitCode::FAILURE;
        }
        None => None,
    };
    let layouts = match layout::settings_file().map(layout::Layouts::load) {
        Some(Ok(layouts)) => Ok(layouts),
        Some(Err(error)) => Err(error),
        None => Ok(layout::Layouts::default()),
    };
    let mut layouts = layouts.unwrap_or_else(|error| {
        eprintln!("Could not read the saved layouts: {error}");
        layout::Layouts::default()
    });
    if let Some(name) = args.layout
        && !layouts.show(&name)
    {
        eprintln!("There is no layout named {name}");
        return ExitCode::FAILURE;
    }
    let password = std::env::var("MIXORA_PASSWORD").ok();
    let access = match Access::new(password, args.users.as_deref()) {
        Ok(access) => access,
        Err(error) => {
            eprintln!("error: {error}");
            return ExitCode::FAILURE;
        }
    };
    let controls = app::Controls {
        access,
        layouts,
        listen: args.listen,
        listen_tcp: args.listen_tcp,
        listen_compat: args.listen_compat,
        bindings: shortcuts,
        midi,
        osc: args.listen_osc.map(|address| OscOptions {
            address,
            from: args.osc_from,
        }),
        tally: TallyOptions {
            to: args.tally_to,
            version: args.tally_version,
        },
        guests: GuestOptions {
            address: args.guests,
            host: args.guest_host,
            folder: mixora_control::settings_folder().unwrap_or_default(),
        },
        plugins: args.plugins.unwrap_or_else(mixora_control::plugins_folder),
    };
    let options = eframe::NativeOptions {
        viewport: egui::ViewportBuilder::default()
            .with_title("Mixora")
            .with_inner_size([1280.0, 800.0])
            .with_min_inner_size([800.0, 500.0]),
        wgpu_options: wgpu_options(),
        ..Default::default()
    };
    let result = eframe::run_native(
        "Mixora",
        options,
        Box::new(|cc| Ok(Box::new(app::App::new(cc, show, args.show, controls)?))),
    );
    match result {
        Ok(()) => ExitCode::SUCCESS,
        Err(e) => {
            eprintln!("error: {e}");
            ExitCode::FAILURE
        }
    }
}

fn wgpu_options() -> egui_wgpu::WgpuConfiguration {
    let options = egui_wgpu::WgpuConfiguration::default();
    let fallback = options.on_surface_status.clone();
    egui_wgpu::WgpuConfiguration {
        // A configure that raced the engine left the surface unconfigured; try again.
        on_surface_status: Arc::new(move |status| match status {
            wgpu::CurrentSurfaceTexture::Validation => egui_wgpu::SurfaceErrorAction::Reconfigure,
            other => fallback(other),
        }),
        ..options
    }
}

fn load(path: Option<&PathBuf>) -> Result<Show, Box<dyn std::error::Error>> {
    if let Some(path) = path {
        return Ok(mixora_control::file::read(path)?);
    }
    let mut show = Show::new(VideoFormat::default())?;
    let template = Template::Basic;
    show.apply(Action::UseTemplate { template })?;
    Ok(show)
}
