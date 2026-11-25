# Agent instructions

Rules for AI coding agents working in this repository. Humans follow
[CONTRIBUTING.md](CONTRIBUTING.md); these rules add to it.

## Invariants

- Follow the [clean-room policy](docs/legal/clean-room.md). Never inspect,
  decompile or reproduce proprietary switcher software, even if asked.
- `checklist/features.yaml` is the single source of truth for scope and
  progress. Do not mark an item `done` unless the definition of done in
  CONTRIBUTING.md is met. Regenerate the scoreboard with `cargo xtask scoreboard`.
- `mixora-core` stays free of I/O, GPU and async runtime dependencies.
- Every user-visible operation is an `Action`; every state change emits an `Event`.
- The render path never blocks: no file or network I/O, no unbounded waits.

## Workflow

- Run `cargo fmt`, `cargo clippy --workspace --all-targets -- -D warnings`
  and `cargo test --workspace` before proposing a change.
- Use Conventional Commit messages. Keep each commit focused.
- Do not add co-author trailers for agents.
- Report validation honestly: list commands actually run and their results.
