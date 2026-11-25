# ADR 0001: Rust for the engine

- Status: accepted
- Date: 2026-11-25

## Context

The engine must render at a fixed frame rate for hours without pauses, run on
Windows, macOS and Linux, and survive faulty inputs and plugins. Candidate
languages were C++, Rust, C# and Go.

## Decision

Write the engine in Rust.

## Consequences

- No garbage-collector pauses on the render path (rules out C# and Go).
- Memory safety removes the crash classes most common in C++ media software.
- Mature bindings exist for GStreamer (`gstreamer-rs`) and GPUs (`wgpu`).
- Contributors need Rust experience; the UI stays in TypeScript to widen the
  contributor pool.
