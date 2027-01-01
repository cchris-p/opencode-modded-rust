---
id: "FEAT-112"
title: "Runs/actions are always visible in the UI and failures are surfaced"
priority: "P1"
type: "feature"
area: "FEAT"
spec: "docs/opencode-server.md"
status: "qa"
created: "2026-12-27"
updated: "2026-12-28"
---

# Runs/actions are always visible in the UI and failures are surfaced

## Summary

Minimum bar: if a run/action is accepted while a session exists, it must appear
in the TUI (busy/queued/retry) even when it fails, and the failure (provider
error, exclusion, unavailable model, abort) must be surfaced. A run must never
silently vanish or leave the TUI with no indication that something failed.

## Current evidence

- `GET /session/status` already reports `busy`/`queued`/`retry` per session and
  merges durable run markers (`crates/opencode-server/src/routes.rs`).
- A failed prompt appends an assistant message with `finish_reason=error` and
  `Provider error: ...` (`run_prompt_turn`), and provider resolution failures
  return an explicit API error (FEAT-109 adds the excluded-provider reason).
- `FEAT-104` adds a `loading` boolean to the same response (still todo).

## Scope

- Confirm and cover with tests that every accepted prompt transitions
  idle → busy/queued → terminal (or retry) and is visible from the first poll,
  including failures before the first token.
- Surface failures as a visible transcript/tost entry and keep the run status
  truthful (no stuck `busy`).
- Include provider-exclusion failures and the direct provider error surface
  (the fallback-exhausted path is gone; see `BUG-148`).
- Reconcile with `FEAT-104` (`loading`) rather than adding a second field.

## Acceptance criteria

- [ ] A prompt accepted on an existing session is visible in `/session/status`
      and the TUI as busy/queued before the first token.
- [ ] A provider/exclusion/model failure produces a visible error in the
      session and a terminal run state, never a silent disappearance or stuck
      `busy`.
- [ ] Queued/retry/abort transitions are covered by tests.
- [ ] `loading` (FEAT-104) is delivered or explicitly folded in.

## Related items

- `FEAT-104` — loading indicator polling field.
- `FEAT-109` — provider exclusion error surfacing.
- `FEAT-110` — fallback-exhausted failure surfacing.


## Dev Notes (2026-12-28)

- Implemented in `H-040` pass 1, merged to `development` in PR #335 (merge `f57dc36`, commit `2028bcd`).
- `GET /session/status` now always emits `loading` (FEAT-104 folded in): computed after the durable `session_run_repo` merge, true only for a non-idle run (`busy`/`queued`/`retry`) with no pending permission/question in the session scope (self + descendants). Resolved input re-activates loading; idle/parked states clear it.
- TUI `api.rs` mirrors the additive `loading` field with `#[serde(default)]`; `docs/opencode-server.md` documents the status fields and pause semantics.
- Tests cover accepted-prompt visibility as `busy` before the first token, `queued` visibility, queued cancellation, abort returning to idle, retry status, pending question/permission park + resolve for self and descendants, durable merged runs, and provider failure leaving a visible `Provider error:` assistant message (`finish_reason=error`) with a terminal idle state.
- Fixed `cancel_queued_prompt` status calculation so cancelling the last waiting prompt while the drain has not yet popped the active head returns `busy` instead of stale `queued`.
- Verification: `cargo fmt --all --check`; `cargo test -p opencode-config`; `cargo test -p opencode-provider --lib fallback` (11 pass); `cargo test -p opencode-server` (121 + 3 pass); `cargo test -p opencode-tui` (368 pass; unrelated timing-sensitive test passed on isolated re-run); `cargo check -p opencode-cli -p opencode-server -p opencode-agent -p opencode-tui`.
- Ready for QA on merged `development`.
