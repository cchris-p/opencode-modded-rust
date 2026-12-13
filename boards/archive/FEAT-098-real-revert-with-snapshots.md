---
id: "FEAT-098"
title: "Real Revert: apply workspace snapshots, roll back the transcript, show the diff, and support redo"
priority: "P1"
type: "feature"
area: "FEAT"
spec: "wiki/v1.md"
status: "todo"
created: "2026-12-13"
updated: "2026-12-13"
---

> **Declined 2026-12-13 (owner):** Real file revert is not part of the owner's
> workflow (Fork/Copy cover it). This feature is **not planned**. Its snapshot
> prerequisite `FEAT-099` was withdrawn, and the menu's prompt-restore action
> ("Rewind prompt") was removed as not useful.

# Real Revert (vanilla parity)

## Summary

Implement true "Revert" from Message Actions: restore workspace files to their
state at the selected message, roll the rendered transcript back to that point,
show an accurate diff preview, and support redo/unrevert. This is the follow-up
to `BUG-108`, which renamed the action to **Rewind prompt** because the current
path only stored a marker.

## Current state (grounded)

- Snapshot plumbing exists: `Snapshot::track/restore/diff/diff_full`
  (`crates/opencode-session/src/snapshot.rs`) and `RevertManager::revert/
  unrevert/cleanup` (`crates/opencode-session/src/revert.rs`).
- The server route `POST /session/{id}/revert` (`crates/opencode-server/src/
  routes.rs`) bypasses `RevertManager` and only calls `set_revert` with the
  request fields; it never applies `Snapshot::restore`, never truncates
  messages, and the TUI sends no snapshot/diff.
- `BUG-108` (option B) renamed the Message Actions action to "Rewind prompt" and
  suppressed marker-only revert cards, so nothing misleading ships while this is
  unbuilt.

## Scope

- Wire the revert route through `RevertManager` (needs the session worktree) so a
  revert records the correct step snapshot, computes the diff, and exposes it.
- On confirm, apply the reverse patch (`Snapshot::restore`/`revert`) and truncate
  the session view to messages before the selected message (`cleanup`), matching
  vanilla.
- Populate the diff preview in `revert_card.rs` and render the rolled-back
  transcript.
- Support redo/unrevert (`RevertManager::unrevert`) with recovery tests.
- Restore the "Revert" label only once the behavior is real.

## Done when

- Revert on a selected message restores workspace files to that point and the
  transcript renders as of that message.
- The diff preview is populated (or an explicit, accurate message replaces it).
- Redo/undo round-trips without data loss; recoverability is verified.
- A local QA check covers a file-changing turn followed by revert + redo.

## Readiness block (2026-12-13, agent)

Not implementation-ready yet — a **missing prerequisite** makes "wire the route
through `RevertManager`" unsafe (destructive, no reliable undo). Grounded findings:

- **Per-step snapshots are computed but never persisted.** `StreamProcessor`
  tracks a hash at `StartStep` (`crates/opencode-session/src/llm.rs:579-591`) and
  pushes `SnapshotPatch { hash, files }` on `FinishStep`/flush
  (`llm.rs:628-652`, `:685-709`), but `take_patches()` (`llm.rs:226`) has **no
  callers** and `SnapshotPatch` is never written to a message.
- **The readers read data nobody writes.** `RevertManager::compute_diff`
  (`revert.rs:224-250`) reads `step_start_snapshot` / `step_finish_snapshot`
  from message metadata, and `prompt.rs:3449-3462` reads them for V2 parts, but a
  repo-wide grep finds **no writer** of those metadata keys.
- **`RevertManager::revert` reverts to the wrong snapshot.** It `Snapshot::track`s
  the *current* worktree (`revert.rs:104-118`) instead of the selected message's
  recorded pre-change snapshot, so the diff is empty and the check-out target is
  wrong.
- **No undo storage.** `SessionRevert` (`session.rs:62-71`) has no field for the
  messages truncated by a revert, so `unrevert` (`revert.rs:135-160`) cannot
  restore the transcript; `cleanup` clears the marker.
- **Apply vs confirm is unspecified.** Message Actions is a single click; there is
  no confirm UI, so "on confirm" in Scope is undefined.
- **`/undo` and `/redo` are prompt-only today.** `handle_undo` restores the last
  user prompt and `handle_redo` re-submits it (`app.rs:3100-3160`); real revert
  would redefine them, which needs an explicit decision.

### Prerequisite status (2026-12-13)

1. **Delivered in `FEAT-099`** (now in `qa`): `SessionPrompt::execute_tool_calls`
   records `step_start_snapshot`, `snapshot_files`, and `step_finish_snapshot` on
   each tool-call assistant message, with a round-trip `Snapshot::revert` test.
2. **This card:** wire the route through `RevertManager` using those snapshots,
   apply reverse patches, truncate, store truncated messages + pre-revert
   snapshot for `unrevert`, populate the diff preview, restore the `Revert` label,
   add the QA script.

Remaining design decision for this card: how `SessionRevert` stores the messages
truncated by a revert so `/redo` can restore them.

## Related

- `FEAT-099` (persist per-step snapshots; prerequisite, delivered)
- `BUG-108` (rename/guard, merged)
- `FEAT-095` (Message Actions parity)
