# Contributing to Mixora

## Before you start

- Read the [clean-room policy](docs/legal/clean-room.md). It is mandatory.
- Find the checklist item your work implements in
  [`checklist/features.yaml`](checklist/features.yaml) (for example `IN-04`).
  Work outside the checklist needs an accepted issue first.

## Development

```sh
cargo fmt --all
cargo clippy --workspace --all-targets -- -D warnings
cargo test --workspace
cargo xtask scoreboard --check
```

CI runs the same commands on Windows, macOS and Linux.

## Commits and pull requests

Commit messages and PR titles follow
[Conventional Commits](https://www.conventionalcommits.org/):

```text
type(scope): outcome
```

- `type`: `feat`, `fix`, `docs`, `refactor`, `perf`, `test`, `build`, `ci`, `chore`, `revert`
- `scope` (optional): crate or area, lowercase, e.g. `core`, `render`, `engine`, `checklist`
- Add `!` after the scope for breaking changes and describe the migration.

One PR delivers one focused outcome. Reference checklist IDs in the PR body.

## Definition of done for a checklist item

An item is marked `done` only when:

1. It works on Windows, macOS and Linux.
2. An automated acceptance test covers its observable behavior.
3. It is exposed as an action or event and usable from automation.
4. It has a short how-to page.
5. Benchmarks show no regression.

## Production acceptance checks

Use the [ordered checks](docs/SCOREBOARD.md#production-acceptance-checks) to plan work.
Reference the check ID and affected feature IDs in the PR. The first feature identifies
the phase. Follow the procedure in the `checks` section of [features.yaml](checklist/features.yaml).
After a full pass, add `evidence` to that check with a Markdown link to a test run or
report identifying the revision, operating systems, setup, expected and observed results.
For partial runs or failures, keep the check open and record the findings in the PR.
Remove stale evidence when a regression reopens a check. Review all linked checks
and the definition of done before changing feature status. Run `cargo xtask scoreboard`
and commit the regenerated scoreboard alongside the checklist.

## Real-time rule

Nothing may block the program output clock: no blocking I/O, unbounded locks
or allocation-heavy work on the render path. Reviews reject violations.
