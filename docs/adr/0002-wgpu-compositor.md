# ADR 0002: wgpu for GPU composition

- Status: accepted
- Date: 2026-11-25

## Context

Mixing, keying, transitions and multiview must run on the GPU on all three
desktop platforms. Native APIs differ: DirectX 12 (Windows), Metal (macOS),
Vulkan (Linux).

## Decision

Use `wgpu` with WGSL shaders for all composition. Media decode and encode stay
in GStreamer; frames move to and from the GPU at the engine boundary.

## Consequences

- One shader and pipeline code path for every platform.
- Headless rendering works without a window, which enables server mode and
  pixel-exact tests in CI.
- Zero-copy import of hardware-decoded frames needs platform-specific work
  later; until then frames are uploaded through staging buffers.
