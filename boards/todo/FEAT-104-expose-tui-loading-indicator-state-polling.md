---
id: "FEAT-104"
title: "Expose ORT TUI loading indicator state in server polling API"
priority: "P2"
type: "feature"
area: "FEAT"
spec: ""
status: "todo"
created: "2026-12-19"
updated: "2026-12-19"
---

# Expose ORT TUI loading indicator state in server polling API

## Summary

Expose the ORT TUI loading/working indicator state through the local server
polling API so Watchdog can mirror it in live session chat on every poll. Today
the TUI computes spinner state from session status and awaiting-input UI state
(`crates/opencode-tui/src/app/app.rs` `sync_prompt_spinner_state`), while
`GET /session/status` only exposes run status (`idle`/`busy`/`queued`/`retry`)
and not the loading indicator state.

## Scope

- Publish a poll-readable per-session field (or additive status endpoint)
  indicating whether the ORT TUI loading indicator is currently active, clearing
  when idle/off-screen or parked on permission/question input.
- Keep the field additive/backward-compatible in `GET /session/status` (or a
  documented equivalent) and available to the existing `CP-112` Watchdog relay
  polling.
- Cover active/clear transitions and awaiting-input cases with tests; document
  the field for Watchdog consumers.

## Non-Goals

- No SSE/websocket streaming or new streaming transport; polling only.
- No Watchdog UI implementation (Watchdog `CP-124`).
- No transcript/content changes.

## Acceptance Criteria

- [ ] Polling API exposes the TUI loading indicator state per active session and
      clears it when inactive/parked.
- [ ] Existing status fields remain compatible; tests cover transitions and
      existing suites stay green.
- [ ] Watchdog `CP-124` can consume the field via the existing relay
      snapshot/poll path.

## Related Items

- Watchdog `CP-124` - live ORT session chat loading indicator
- Standards `STD-242` - cross-repo coordination card
- `FEAT-100` - existing ORT permission bridge/server discovery contract
- `FEAT-101` - long-session paged transcript loading indicator precedent
