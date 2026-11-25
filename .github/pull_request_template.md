<!--
PR title: feat|fix|docs|refactor|perf|test|build|ci|chore|revert, optional scope, then ": outcome".
Example: feat(render): add wipe transition
-->

## Summary

<!-- What does this change and why? Link issues with "Fixes #123". -->

Checklist items: <!-- e.g. TR-02, or "none" -->

## Verification

<!-- Commands you ran and their results. Note any OS you could not test on. -->

## Checklist

- [ ] `cargo fmt`, `cargo clippy --workspace --all-targets -- -D warnings` and `cargo test --workspace` pass
- [ ] New behaviour is an `Action` with `Event`s and has tests
- [ ] `checklist/features.yaml` and `docs/SCOREBOARD.md` updated if status changed
- [ ] Follows the [clean-room policy](https://github.com/ThiruvarankanM/mixora/blob/main/docs/legal/clean-room.md)
