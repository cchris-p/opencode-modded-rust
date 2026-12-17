---
id: "FEAT-099"
title: "Persist per-step worktree snapshots on tool-call messages (Real Revert prerequisite)"
priority: "P1"
type: "feature"
area: "FEAT"
spec: "wiki/v1.md"
status: "archived"
created: "2026-12-13"
updated: "2026-12-16"
---

> **Withdrawn 2026-12-13 (owner):** This card existed only to enable `FEAT-098`
> Real Revert, which is declined. The per-tool snapshot persistence it described
> was removed from the live loop. Kept as history only.

# Persist per-step worktree snapshots (FEAT-098 prerequisite)

> **ID note:** originally `FEAT-099` (real-revert snapshot persistence); archived
> when the feature was withdrawn. The active `FEAT-099` ID was later reused by
> `Align fleet-default model and per-session selection with the centralized
> config convention.md` (H-031, `STD-235`). Retained as history.

## Summary

Real `Revert` (`FEAT-098`) needs a recorded snapshot of the worktree *before* each
tool batch, plus the files that batch changed. The old `StreamProcessor` in
`crates/opencode-session/src/llm.rs` computed `SnapshotPatch { hash, files }`, but
it is never constructed in the live prompt loop, its `take_patches()` has no
callers, and nothing ever wrote `step_start_snapshot` / `step_finish_snapshot` to
a message. This card wires snapshot persistence into the real loop so revert has
real data to target.

## Implementation

- `crates/opencode-session/src/prompt.rs` `SessionPrompt::execute_tool_calls`:
  track `Snapshot::track(directory)` before executing a non-empty tool batch.
- After the tool results are appended, `persist_snapshot_metadata` writes onto the
  assistant message that issued the calls:
  - `step_start_snapshot` — the pre-tool-execution tree hash.
  - `snapshot_files` — the changed-file list (from `Snapshot::diff`).
  - `step_finish_snapshot` — the post-execution tree hash (from `Snapshot::track`).
- Snapshots use the existing private `.opencode/snapshot` git dir, so the user's
  real repo index is untouched.
- Skipped under `cfg!(test)` so unit tests that run the loop against `.` do not
  create a snapshot repo in the crate directory; the storage helper has its own
  test.

## Verification

- New test `prompt::tests::persist_snapshot_metadata_records_revert_data`:
  pre-state "one" -> post-state "two" records `step_start_snapshot`,
  `snapshot_files = ["a.txt"]`, and `step_finish_snapshot`; `Snapshot::revert`
  with the recorded patch restores "one". PASS.
- `SCOPEMUX_SKIP_NATIVE_BUILD=1 cargo test -p opencode-session --lib` — 196 passed;
  the only 2 failures are the pre-existing macOS `instruction::tests::test_find_up_*`
  path-canonicalization failures (reproduced on a clean tree).
- `cargo fmt --all -- --check` clean.

## Related

- `FEAT-098` Real Revert (consumes this data)
- `BUG-108` (renamed Revert -> Rewind prompt until this existed)
