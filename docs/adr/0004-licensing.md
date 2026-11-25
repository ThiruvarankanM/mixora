# ADR 0004: Dual license MIT OR Apache-2.0

- Status: accepted
- Date: 2026-11-25

## Context

Options were GPL-3.0 (like OBS Studio and CasparCG) or permissive licensing.
Mixora will optionally integrate the proprietary NDI SDK and depends on
MIT-licensed OMT and LGPL GStreamer.

## Decision

License all Mixora code under `MIT OR Apache-2.0`, the Rust ecosystem standard.

## Consequences

- Optional proprietary SDK integrations (NDI, vendor capture SDKs) can ship as
  plugins without license conflicts.
- Apache-2.0 provides an explicit patent grant.
- Third parties may build closed products on Mixora; this is accepted in
  exchange for maximum adoption.
