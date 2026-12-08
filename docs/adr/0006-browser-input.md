# ADR 0006: Browser inputs through an installed Chromium

- Status: accepted
- Date: 2026-12-08

## Context

Graphics and overlays are often web pages, so a browser input has to render
HTML with transparency on Windows, macOS and Linux. GStreamer's `wpesrc` only
exists on Linux.

Options considered:

- Embed CEF: full control, but about 200 MB per platform and a hard
  three-OS build.
- `wpesrc`: Linux only.
- Drive a Chrome, Edge, Chromium or Brave the user already has, headless, over
  the DevTools protocol.

## Decision

Start the installed browser headless with a private temporary profile and read
its frames with `Page.startScreencast` as PNG, after overriding the default
background to transparent. `MIXORA_BROWSER` points at a specific binary. The
client runs on its own thread, so the render loop only picks up finished frames.

## Consequences

- No extra download, and pages render exactly as in Chrome.
- A browser must be installed; without one the input reports an error.
- Frames arrive only when the page repaints, which suits overlays. PNG
  decoding caps very busy pages below the show frame rate.
