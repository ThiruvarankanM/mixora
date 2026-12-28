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

## Disk space

`target/` once grew to 290 GB, because several worktrees built into one folder
and Cargo never removes old builds.

- Give every worktree its own `target/`. Never point `CARGO_TARGET_DIR` or
  `--target-dir` at the folder of another checkout.
- When a worktree is finished, remove it with `git worktree remove`.
- Check `du -sh target` before and after long sessions. Above 30 GB, ask the
  owner to run `cargo clean`, once no build or test is running.
- Keep the reduced debug info in `[profile.dev]`. For a debugger session, set
  `CARGO_PROFILE_DEV_DEBUG=full` for that command only.

## Started programs

A crash or a forced stop skips `Drop`, which once left 34 hidden browsers running.

- A long-running program that Mixora starts must also end when Mixora is killed.
  Follow `watch` and `sweep` in `crates/mixora-media/src/browser.rs`.
- Test it by killing the owner, not only by dropping it.
- After stopping a test early, check that nothing it started still runs.

## Workflow

- Run `cargo fmt`, `cargo clippy --workspace --all-targets -- -D warnings`
  and `cargo test --workspace` before proposing a change.
- Use Conventional Commit messages. Keep each commit focused.
- Do not add co-author trailers for agents.
- Report validation honestly: list commands actually run and their results.
