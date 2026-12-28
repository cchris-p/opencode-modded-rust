---
id: "FEAT-104"
title: "Expose ORT TUI loading indicator state in server polling API"
priority: "P2"
type: "feature"
area: "FEAT"
spec: ""
status: "qa"
created: "2026-12-19"
updated: "2026-12-28"
---

# Expose ORT TUI loading indicator state in server polling API

## Summary

Expose an additive per-session `loading` boolean in ORT's local
`GET /session/status` response so Watchdog can mirror the ORT TUI loading /
working indicator in live session chat on every existing poll. The server can
derive this from run status plus pending permission/question state it already
owns; no Watchdog-specific endpoint or streaming transport is needed.

## Refined Contract (2026-12-19)

- `GET /session/status` returns `HashMap<String, SessionStatusInfo>`; add
  `pub loading: bool` to `SessionStatusInfo` and always serialize it.
- `loading` is `true` for a session only when **both** are true:
  1. the session's resolved run state is non-idle (`busy`, `queued`, or
     `retry`, including run states merged from `session_run_repo`), and
  2. no pending permission or question request exists for the session or any
     of its descendant (`task`) sessions.
- Otherwise `loading` is `false`: idle, parked awaiting permission or question,
  or no active run.
- This is a per-session server working indicator. For the TUI-active session it
  matches `sync_prompt_spinner_state` (`!Idle && !awaiting_input`); being
  per-session lets Watchdog show activity for other live sessions even while
  the TUI is viewing a different one.
- Compute the field after all status sources (in-memory status plus durable
  shared-run merge) are finalized, reusing the existing session-scope/pending
  permission/question helpers so parent/descendant behavior matches the
  existing permission and question routes.
- Implementation area: `crates/opencode-server/src/routes.rs` (`session_status`,
  `SessionStatusInfo`). Document the `loading` field and pause semantics in the
  existing server status API documentation/invariant reference.

## Scope

- Add the additive `loading` field and derivation in the ORT server.
- Cover idle, busy, queued, retry, pending permission/question (self and
  descendant), resolved-prompt re-activation, and run-finished transitions.
- Keep existing status fields and consumers compatible; no migrations or new
  transport.

## Non-Goals

- No SSE/WebSocket streaming.
- No TUI route/off-screen reporting or Watchdog UI implementation (`CP-124`).
- No transcript/content changes.
- No vanilla OpenCode fallback.

## Acceptance Criteria

- [ ] `GET /session/status` includes boolean `loading` for every listed session.
- [ ] `loading` is true only for non-idle runs with no pending permission or
      question in the session scope; it clears for idle, parked input, and
      resolved-input transitions as covered by tests.
- [ ] Durable merged run statuses participate in the derivation.
- [ ] Existing `SessionStatusInfo` fields/tests stay compatible and the new
      field semantics are documented.

## Verification

- Add/extend Rust server tests for the transition matrix above and run the
  relevant `cargo test` suites.
- Verify against a local ORT server that `/session/status` emits `loading` for
  a busy unparked session and omits loading while idle or awaiting input.

## Related Items

- Watchdog `CP-124` - live ORT session chat loading indicator consumer
- Standards `STD-242` - cross-repo coordination card
- `FEAT-100` - existing ORT permission bridge/server discovery contract
- `FEAT-101` - long-session paged transcript loading indicator precedent


## Dev Notes (2026-12-28)

- Delivered by `H-040` pass 1 (`FEAT-112` branch) and merged to `development` in PR #335 (merge `f57dc36`, commit `2028bcd`).
- `SessionStatusInfo` now has always-serialized `pub loading: bool`; derived after the durable `session_run_repo` merge as `non-idle && no pending permission/question in session scope (self + descendants)`.
- TUI `SessionStatusInfo` parser includes `#[serde(default)] pub loading: bool`; server docs describe the field and pause semantics.
- Tests cover idle/busy/queued/retry, durable merged runs, pending permission/question (self and descendant), and resolve re-activation transitions.
- Verification: `cargo test -p opencode-server` (121 + 3 pass), `cargo test -p opencode-tui` (368 pass), `cargo fmt --all --check`.
- Ready for QA on merged `development`.
