# Architecture

Mixora separates the **engine** (the machine room) from **controllers** (the
remote controls). The engine owns all show state and the program output clock.
Controllers are stateless views that send actions and receive events.

```
┌───────── Controllers ─────────┐
│ desktop · browser · tablet ·  │
│ Stream Deck · scripts         │
└──────────────┬────────────────┘
     actions ↓ │ ↑ events
┌──────────────▼────────────────┐
│ Engine                        │
│  Show state (mixora-core)     │
│  Frame clock (mixora-engine)  │
│  GPU mixer (mixora-render)    │
│  Inputs / outputs (planned)   │
└───────────────────────────────┘
```

## Crates

| Crate | Responsibility | Allowed dependencies |
|---|---|---|
| `mixora-core` | Show model, actions, events, state transitions, show files | Pure Rust, `serde`. No I/O, GPU or async runtime |
| `mixora-render` | GPU composition of layers into program and preview frames | `wgpu`, `mixora-core` |
| `mixora-media` | Decoding files into RGBA frames | `image`. No GPU |
| `mixora-data` | Reading spreadsheets, JSON, XML, feeds and text into tables | `calamine`, `csv`, `roxmltree`, `ureq`, `mixora-core`. No GPU |
| `mixora-plugin` | Reading and checking [plugin folders](how-to/plugins.md) ([ADR 0008](adr/0008-plugins.md)) | `mixora-core`. No GPU |
| `mixora-engine` | Real-time frame clock, render thread, media loading, controllers | `mixora-core`, `mixora-data`, `mixora-render`, `mixora-media` |
| `mixora-app` | Desktop app (`mixora`): egui UI on the compositor's GPU device ([ADR 0005](adr/0005-desktop-ui.md)) | `mixora-engine`, `eframe` |
| `mixora-control` | WebSocket, HTTP and TCP APIs ([docs/api.md](api.md)) and the `mixora-server` binary | `mixora-engine`, `axum`, `tokio` |

Planned crates (added in the phase that needs them): `mixora-audio`. Live capture and outputs (GStreamer) will
extend `mixora-media`.

## Core model

- **Show**: inputs, preview and program selection, overlays, transitions.
- **Action**: a named, serializable request (for example `Cut`, `Fade`,
  `SetPreview`). Every UI button, shortcut, API call, trigger and script
  produces actions. This is what makes everything automatable.
- **Event**: a serializable record of a state change (for example
  `ProgramChanged`). Automation listens to events.
- **Reducer**: `Show::apply(action) -> Result<Vec<Event>, ActionError>`.
  Deterministic and side-effect free, so it is fully unit-testable and can be
  replayed from a log.

## Real-time rules

1. The frame clock runs on its own thread and never waits on I/O.
2. Controllers talk to the engine through bounded channels; a slow client is
   dropped, never waited on.
3. Every frame records render time; missed deadlines are counted as dropped
   frames and exposed to the health panel.

## Decisions

Architecture decisions are recorded in [docs/adr](adr/).
