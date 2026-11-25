# ADR 0003: All control flows through actions and events

- Status: accepted
- Date: 2026-11-25

## Context

Commercial switchers expose some functions to shortcuts but not to triggers,
scripts or the API, which users report as missing automation. Mixora's goal is
that every event can trigger every action.

## Decision

- Every state change is requested through a serializable `Action`.
- The core applies actions with a pure reducer that returns `Event`s.
- UI, shortcuts, API, triggers, macros and scripts are all action producers.
  None has a private path into state.

## Consequences

- Automation coverage is complete by construction.
- Macros and show logs are lists of actions; replaying them is deterministic.
- Every new feature must define its actions and events before UI work.
