# ADR 0005: egui desktop app on the compositor's GPU device

- Status: accepted
- Date: 2026-11-25

## Context

The desktop app shows live preview and program monitors next to the switcher
controls. Copying each rendered frame back to the CPU and up again for display
costs bandwidth and adds a frame of latency at 4K. The UI toolkit has to run
on Windows, macOS and Linux and be able to draw our wgpu textures.

Options considered:

- Web UI in a webview (Tauri): familiar tooling, but monitors would need a
  video stream or a CPU copy per frame.
- Qt: mature, but C++ bindings and a heavy dependency for a Rust codebase.
- egui with eframe on wgpu: immediate mode, pure Rust, and it can draw any
  wgpu texture created on its own device.

## Decision

Build the desktop app with eframe using its wgpu backend. The app creates the
compositor on eframe's device and queue, so preview and program are drawn
straight from the textures the engine renders into, with no copies.

The app is a controller like any other: it sends actions through the engine's
`Controller` and reads state from snapshots and events. It never mutates the
show directly.

## Consequences

- Monitors are zero-copy and add no latency.
- `mixora-render` and egui must use the same wgpu major version; upgrades
  move together.
- Immediate mode redraws the UI at the display rate, which is cheap at the
  size of a switcher UI but needs care for large input lists.
- The browser remote stays a separate, simpler UI built on the WebSocket API.
