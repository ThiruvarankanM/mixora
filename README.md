# Mixora

**The open live production studio.**

Mixora is a free, open-source, cross-platform live video production switcher.
It aims to cover every capability of commercial software switchers such as
vMix, and to go further in usability, automation and customization.

> **Status: Phase 1 (core switcher) in progress.** Mixora is not usable for live shows yet.
> Track progress on the [scoreboard](docs/SCOREBOARD.md).

## Goals

- **Every job a broadcast switcher does**, verified by a public
  [feature checklist](checklist/features.yaml) and automated tests.
- **Easier to use**: Simple, Pro and Custom modes over one engine.
- **Automate anything**: every event can trigger every action.
- **Runs everywhere**: Windows, macOS and Linux, controlled from any browser.
- **No artificial limits**: inputs, outputs and resolution are bound only by hardware.

## Architecture

```
Controllers (desktop app, browser, tablet, Stream Deck, API)
                     │  control API
┌────────────────────▼────────────────────┐
│ Engine (Rust)                           │
│ inputs → GPU mixer (wgpu) → outputs     │
│ audio · replay · automation · plugins   │
└─────────────────────────────────────────┘
```

See [docs/architecture.md](docs/architecture.md) and the
[project proposal](docs/proposal/Mixora-Proposal.pdf).

## Repository layout

| Path | Purpose |
|---|---|
| `crates/mixora-core` | Domain model: inputs, actions, events, show state, show files |
| `crates/mixora-render` | GPU compositor built on wgpu |
| `crates/mixora-media` | Decodes media files into frames |
| `crates/mixora-engine` | Real-time frame clock, render thread and controllers |
| `crates/mixora-app` | Desktop app with live preview/program monitors |
| `crates/mixora-script` | Runs scripts without file or network access |
| `crates/mixora-control` | WebSocket control API, browser remote and the headless `mixora-server` |
| `xtask` | Developer tasks (scoreboard generation, checks) |
| `checklist/features.yaml` | Master feature checklist (source of truth for progress) |
| `docs/` | Architecture, decisions (ADRs), proposal, scoreboard |

## Installing

Download the installer for your system from
[Releases](https://github.com/ThiruvarankanM/mixora/releases).

- **macOS** (12 or newer): open the `.dmg` and drag Mixora to Applications.
  GStreamer is included. The app is not notarized yet, so macOS blocks it the
  first time. Open **System Settings → Privacy & Security** and choose
  **Open Anyway**.
- **Windows** (10 or newer): run `mixora_x.y.z_x64-setup.exe`. GStreamer is
  included. Windows SmartScreen may warn about an unsigned app; choose
  **More info → Run anyway**.
- **Linux** (Debian or Ubuntu): `sudo apt install ./mixora_x.y.z_amd64.deb`
  installs Mixora and the GStreamer packages it needs.
- **Docker**: see [Run Mixora in Docker](docs/how-to/docker.md) for a server
  without a screen.

New to Mixora? Start with the [how-to guides](docs/how-to/README.md).

## Building

Requires the Rust toolchain pinned in [`rust-toolchain.toml`](rust-toolchain.toml).
On Debian or Ubuntu, also install `libasound2-dev`, and `libpulse-dev` for the
`gstreamer` feature.

```sh
cargo build --workspace
cargo test --workspace
cargo run -p mixora-app -- [show.json]             # desktop app
cargo run -p mixora-engine --bin mixora-bench -- --seconds 10
cargo run -p mixora-control --features gstreamer --bin mixora-server  # headless with program audio
```

Video, camera, audio, recording and streaming need
[GStreamer](https://gstreamer.freedesktop.org/) 1.24 or newer and the
`gstreamer` feature. Recording and streaming use an H.264 encoder (hardware
when available, otherwise x264 or OpenH264) and an AAC encoder, and ProRes uses
VideoToolbox or FFmpeg's encoder; on Linux install
the `plugins-bad`, `plugins-ugly` and `libav` packages. On macOS, allow camera
and microphone access for your terminal the first time.

```sh
cargo run -p mixora-app --features gstreamer
```

If a virtual machine struggles with hardware encoding, set
`MIXORA_H264_MODE=x264-live` before launching Mixora. This requests the
GStreamer x264 encoder with two worker threads and the ultrafast preset for
each H.264 output. This can reduce image quality at the same bitrate.
Recording and streaming report an error if x264 is unavailable. Unset the
variable or use `auto` to restore hardware-first selection. ProRes is unaffected.

On the headless server, set `MIXORA_GPU_NV12=1` before launch to try shared
GPU conversion for H.264 recording and streaming. This packs the Program
picture once as 8-bit limited-range BT.709 NV12. It requires a width
divisible by four, an even height and enough GPU storage. Unsupported
sizes, ProRes and Apple's hardware encoder use RGBA. Check `input_format` on each active output via
`get_diagnostics`. The desktop path is unchanged.

The control protocol is described in [docs/api.md](docs/api.md).

### Control the desktop show from a browser

Run `cargo run -p mixora-app --features gstreamer -- --listen 127.0.0.1:8088`
and open `http://127.0.0.1:8088/`. The remote controls the same show as the
desktop. Opening another show reconnects clients automatically. Remote
control is off by default. For a phone or tablet, set `MIXORA_PASSWORD`,
bind to the computer's LAN address and open that address on your device.
See [network access](docs/api.md) for authentication and TLS guidance.

### Desktop app

Click an input name to cue it to preview, double-click to take it to program.
Choose **Edit** to rename, move, zoom, rotate, crop or remove an input.
X and Y are offsets from center in output widths and heights. Use zoom 0.25,
X 0.35 and Y 0.35 for a small picture near the lower right. Click **Apply**
to update the shot, including any live overlay using that input.
Use **Overlays** beside the T-bar to put an input on Program above the
current shot. Choose a channel and an input, or select **Off** to clear it.
Channel 8 draws on top. Overlays stay on air during transitions and save with the show.

Shows open and save from the top bar. **Audio buses** makes separate mixes for
recordings, streams and sound devices, and **Screens** fills up to four
displays with program, preview, a multiview or any input (Escape closes one). The bottom bar shows render time,
dropped frames and the master audio meter. While recording or streaming,
it also shows frames queued for each encoder. A full queue can drop frames.
Open **Timing** for source frame counts, encoder queue losses and the difference
between incoming audio and video timestamps. Hover over **Source error · Retry**
for details and click it after restoring media. Failed capture devices retry
every five seconds. Five seconds without buffers also triggers a device fault.
Silent audio buffers still count as activity. A failed source keeps its ID,
placement and bus assignments.
Returning the T-bar to zero cancels a manual transition. Check the stream button
for transmitting versus configured destinations and hover for details. Wait for
the recording's **Saved** status before using the file. **+ Add input** adds color bars,
black, an image, an image sequence, a video, an audio file, a web page, a
camera or an audio device; animated GIFs play as looping video. Web pages need
Chrome, Edge, Chromium or Brave installed and keep their transparency. Each
tile has mute (M), solo (S), a fader and a meter; videos, sequences and audio
files also have play/pause, loop and restart buttons. **Record** saves program with its audio
as H.264 to MP4, MOV or MKV, or as ProRes to MOV for editing. **Stream** sends
it to one or more RTMP, SRT or WHIP servers at once, or write HLS files for your own web server; enter each server URL with its
stream key on its own line. If one server drops, the others keep streaming.

| Key | Action |
| --- | --- |
| Space | Cut |
| Enter | Auto transition |
| 1–9 | Cue input to preview |
| Cmd/Ctrl + 1–9 | Take input to program |

### Custom keyboard shortcuts

Pass `--shortcuts keys.json` to the desktop app. Each entry binds one
[API action](docs/api.md) and overrides the default for that key. Use
`Command` for Cmd on macOS or Ctrl on Windows and Linux. `Shift` and `Alt`
are also supported. Input numbers in the JSON are persistent show IDs.

```json
[
  {"key":"F1","action":{"action":"set_overlay","channel":1,"input":3}},
  {"key":"Shift+F1","action":{"action":"set_overlay","channel":1,"input":null}},
  {"key":"Command+F2","action":{"action":"transition","kind":"fade","duration_ms":500}}
]
```

## Contributing

Read [CONTRIBUTING.md](CONTRIBUTING.md) and the
[clean-room policy](docs/legal/clean-room.md) before contributing.

## License

Licensed under either of [Apache License 2.0](LICENSE-APACHE) or
[MIT license](LICENSE-MIT) at your option.

Mixora is an independent project and is not affiliated with vMix or StudioCoast.


### Check a recording after stopping

Open the **Saving**, **Saved** or **Save failed** menu beside Record to see
pending files and the last 32 results, including input recordings. Match
the ID to the file path. A failed save includes the reason. You can start a
new recording to a different file while the previous one finishes.
