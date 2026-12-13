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

## Related

- `BUG-108` (rename/guard, merged)
- `FEAT-095` (Message Actions parity)
