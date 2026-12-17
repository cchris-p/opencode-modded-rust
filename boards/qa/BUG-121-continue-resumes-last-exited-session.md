---
id: "BUG-121"
title: "Continue resumes the last updated session even when it is still running instead of the last exited session"
priority: "P1"
type: "bug"
area: "BUG"
spec: "invariants/runtime-lifecycle.md"
status: "qa"
created: "2026-12-17"
updated: "2026-12-17"
---

# Continue resumes the last updated session even when it is still running instead of the last exited session

## Summary

`ort --continue` (and the TUI's implicit "continue latest" resolution) picks the
most recently updated root session without checking whether that session is
still running. A currently running session is continuously updated, so it wins
the ordering over sessions the user actually exited. `--continue` must resume
the last **exited** session, not the last **running** one.

## Reported behavior

Owner report (2026-12-17):

> continue should literally continue the last exited session, not the last
> running one.

## Code evidence

- `resolve_requested_session` (`crates/opencode-cli/src/main.rs:1685`) reads
  `session_repo.list(None, 100)` and takes the first root session
  (`parent_id.is_none()`) with no running/exited filter (`main.rs:1695-1700`).
- `resolve_remote_session` (`crates/opencode-cli/src/main.rs:1977`) fetches
  `/session?roots=true&limit=100` and likewise takes the first root session
  (`main.rs:1988-1994`).
- `SessionRepository::list` (`crates/opencode-storage/src/repository.rs:261`)
  orders by `updated_at DESC`, so a session with an active run — whose
  `updated_at` keeps advancing — sorts ahead of older exited sessions.
- Server-side running state lives in `SESSION_RUN_STATUS` / active prompts
  (`crates/opencode-server/src/routes.rs:396`, `:421`) and is exposed through
  `GET /session/status` (`routes.rs:481`); lifecycle status
  (`SessionStatus::Active|Completed|Archived|Compacting`) does not by itself
  mean "currently running".

## Required change

- Make `--continue` select the most recently **exited** root session.
  - A session is **running** while it has an active run/prompt (`busy`,
    `queued`, `retrying`, or an active prompt) and is ineligible as an
    implicit `--continue` target.
  - A session is **exited** when no run is active and its last turn has
    reached a durable terminal state.
  - Among eligible exited sessions, select by recency of their last durable
    activity/terminal update; a running session's continuous updates must
    never outrank them.
- Apply the same rule to direct-store CLI resolution
  (`resolve_requested_session`) and server-backed resolution
  (`resolve_remote_session`). The server must expose enough
  running/exited/eligibility information for remote `--continue` clients.
- Explicit `--session <id>` and explicit attach still address any stored
  session, including a running one; only implicit `--continue` selection is
  constrained.
- Do not change workspace scoping or child-session filtering beyond what this
  rule requires.

## Invariants

Recorded in `invariants/runtime-lifecycle.md` and
`invariants/session-durability.md`: `--continue` must never resume a running
session; it selects the last exited root session.

## Non-goals

- Changing explicit `--session`/attach behavior.
- Changing how sessions are created, persisted, or displayed in `session list`.
- Background-run policy (leaving a run active after TUI exit).

## Done when

- `--continue` skips running sessions even when they have the newest
  `updated_at`, and selects the most recently exited root session.
- Both direct-store and remote resolution paths implement the same rule.
- Unit/regression tests cover a newer running session plus an older exited
  session (and no exited session present).
- Manual QA on `ort` confirms `--continue` reopens the last exited session,
  not a concurrently running one.

## QA

- [ ] With one exited session A and a newer still-running session B,
      `ort --continue` resumes A.
- [ ] When only a running session exists, `--continue` does not resume it.
- [ ] `ort --session <running-id>` still targets the running session
      explicitly.

## Dev Notes

- Filed from owner report on 2026-12-17.
- Invariant established in `invariants/runtime-lifecycle.md` and
  `invariants/session-durability.md`.
- Implementation in working tree (uncommitted, 2026-12-17):
  - Added durable `session_runs` table + `SessionRunRepository`
    (`crates/opencode-storage/src/schema.rs`, `repository.rs`) with
    `(session_id, owner_pid)` markers; `list_live_runs` ignores markers whose
    PID is no longer alive.
  - Server `set_session_run_status` persists `busy`/`queued`/`retry` markers
    and removes the owning PID's marker on `Idle`; `/session/status` merges
    live durable markers from other local servers.
  - CLI `resolve_requested_session` filters live running session ids before
    picking the newest root; `resolve_remote_session` sorts by `time.updated`
    and filters non-idle sessions from `/session/status`.
  - Invariants updated in `invariants/runtime-lifecycle.md` and
    `invariants/session-durability.md`; `USER_GUIDE.md` documents the skip.
- Tests: `opencode-storage` 12 passed; `opencode-server` 107 + 3 integration
  passed; `opencode-cli` continue resolution tests passed (full CLI suite has
  one unrelated pre-existing flaky port test
  `find_available_port_returns_base_when_free`).
- Committed on `development` via PR #292 (`5fd863e`, 2026-12-17) after rebasing
  onto the latest `development`; `opencode-storage` (12 + 2 integration),
  `opencode-server` (107 + 3 integration), and `opencode-cli continue` (4)
  tests passed.
