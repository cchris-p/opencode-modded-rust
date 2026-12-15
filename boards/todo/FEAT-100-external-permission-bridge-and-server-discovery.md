---
id: "FEAT-100"
title: "External ORT permission-request bridge and all-session server discovery"
priority: "P1"
type: "feature"
area: "FEAT"
spec: ""
status: "todo"
created: "2026-12-15"
updated: "2026-12-15"
---

# External ORT permission-request bridge and all-session server discovery

## Summary

Give external control planes (Watchdog) a supported, discoverable, read/write
settled contract for **ORT only**:

1. discover every live ORT server on a host (all workspaces, including detached
   or orphaned servers), and
2. list/resolve pending permission requests across **all live ORT sessions**
   on each server (root sessions and child/subagent sessions, all workspaces,
   all run states), not just the session currently selected in a TUI.

This card is the ORT-side contract. The Watchdog discovery and dashboard cards
are `CP-086` and `CP-087`; this card does not build a Watchdog UI or reverse
proxy.

## Scope boundary (hard)

- **ORT only.** Target the ORT harness/binary (`opencode-modded-rust` /
  `scopemux-code`) and the ORT session store (`$OPENCODE_ORT_DATA_DIR`,
  `$OPENCODE_DATA_DIR`, Linux `~/.local/share/opencode-ort/opencode.db`,
  macOS `~/Library/Application Support/opencode-ort/opencode.db`).
- **Never detect, list, control, or reply to vanilla `opencode` processes,
  `opencode serve --service` instances, vanilla session stores, or vanilla
  sessions from the shared archive.** No vanilla host/session fallback is
  allowed.
- **All live ORT sessions must be represented:** every live ORT `serve` process
  (TUI-spawned `serve`, direct `serve`, and detached/orphaned servers), and
  every ORT session known to that server via `GET /session` — roots and
  child/subagent sessions, all workspace identities, all run states
  (`idle`/`busy`/`queued`/`retry`) and lifecycle states
  (`active`/`completed`/`archived`/`compacting`). Historical ORT sessions with
  no live server may be joined from the ORT archive as read-only context, but
  they cannot have live pending permissions.

## Current evidence

- Permission API already exists per ORT server:
  - `crates/opencode-server/src/routes.rs:7176` mounts `GET /permission` and
    `POST /permission/{id}/reply`.
  - `PermissionRequestInfo` carries `id`, `session_id`, `permission`,
    `patterns`, `tool`, `input`, and `message` (`routes.rs:7183`).
  - `GET /permission` returns all pending requests in that server's
    `PERMISSION_REQUESTS` map, unscoped by workspace/session, so it already
    covers root and child sessions on that server.
  - Replies accept `once`, `always`, `reject`, and `permanent`; the server
    resolves the waiter and broadcasts `permission.replied` plus
    `session.updated` (`source: permission.reply`) (`routes.rs:7278-7379`).
- Session API for all-session discovery already exists:
  - `GET /session` with no workspace/directory filter returns all sessions
    loaded from the ORT store (`routes.rs:366`; server loads all stored sessions
    at startup in `crates/opencode-server/src/server.rs:202`);
    `roots=false` includes child sessions.
  - `GET /session/status` returns status for all sessions in that server
    (`routes.rs:492`).
  - `GET /session/{id}/children` can expand child sessions explicitly.
- TUI reconciliation:
  - `sync_pending_interactions` fetches `list_permissions()` and rebuilds the
    prompt (`crates/opencode-tui/src/app/app.rs:4260`), driven by
    `session.updated` events/polling.
  - The TUI event forwarder currently maps `session.updated` and a few other
    event types (`app.rs:6450`); `permission.replied` itself is not handled
    directly, so external-reply clearing depends on the accompanying
    `session.updated` or the next sync.
- Discovery today is human-only:
  - `ort` starts a fresh local `serve` per TUI
    (`crates/opencode-cli/src/main.rs:1270`, `:1440`) on loopback.
  - `opencode-modded-rust debug servers` prints `pid`, `ppid`, `orphaned`,
    `cwd`, and `args` (`main.rs:5795`), but has no JSON contract and does not
    parse/expose the bind host/port/base URL or health.
  - `same_exe` already recognizes `opencode-modded-rust` and `scopemux-code`
    (`crates/opencode-cli/src/server_lifecycle.rs:238`).
- Semantics/defects that affect the bridge:
  - `always` is accepted by the route, but the server ask callback only applies
    a rule for `permanent` (`routes.rs:4963-5060`, `:7305`); `always`
    currently behaves like `once`, not the documented session-scoped grant.
  - `BUG-084`: child/subagent runners currently lack the permission ask
    callback, so subagent asks are silently auto-approved and never reach
    `GET /permission`. This must be fixed for true all-ORT-session coverage.
  - `BUG-050`: permanent-allow project config writes can fail intermittently;
    the reply response's `path`/`error` must be surfaced honestly.

## Deliverables

### 1. Machine-readable ORT server discovery

Add a stable JSON mode to `debug servers` (proposed:
`opencode-modded-rust debug servers --json`; keep human output unchanged).
It must report every live ORT serve process on the host, not just the current
workspace, with at least:

```json
{
  "harness": "ort",
  "servers": [
    {
      "harness": "ort",
      "pid": 123,
      "ppid": 122,
      "orphaned": false,
      "workspace": "/abs/cwd",
      "bind_host": "127.0.0.1",
      "port": 3187,
      "base_url": "http://127.0.0.1:3187",
      "healthy": true
    }
  ]
}
```

- Parse `--port` / `--hostname` (defaults excepted), normalize the client URL
  to loopback when bound to `0.0.0.0`, probe `/health` with a bounded timeout,
  and never emit environment variables, tokens, prompt text, or transcripts.
- Include detached/orphaned servers with `orphaned: true`; do not reap anything
  from a read-only JSON command.
- Document the ORT-only selection rule (binary identity and harness field) so
  consumers never substitute vanilla `opencode`.

### 2. Documented all-session + permission contract for external clients

Document and test the read-only/write contract an external relay uses:

- `GET /health` — liveness.
- `GET /session?limit=100000` (no workspace filter; `roots=false`) — all ORT
  sessions known to the server; join `GET /session/status` for run/lifecycle
  state; use `parent_id` / `GET /session/{id}/children` to represent
  root/child/subagent hierarchy.
- `GET /permission` — all pending requests across all sessions on that server;
  join `session_id` to session metadata.
- `POST /permission/{id}/reply` with
  `{"reply":"once"|"always"|"reject"|"permanent","message":...}` —
  returns `{ok, path?, error?}`.

Keep all endpoints loopback-only. External access must come through a trusted
local relay/SSH path, never by exposing the ORT port to browsers/tailnet.

### 3. External-reply reconciliation in the TUI

Add explicit handling of `permission.replied` in the TUI event forwarder/reducer
(or an immediate `sync_pending_interactions` on that event) so an external
reply clears the matching prompt promptly, including while a turn is streaming.
Ensure pending counts, prompt `is_open`, and `awaiting_input` reconcile when a
request is answered by another client, and that resolving a request for another
session on the same server does not clear the active session's unrelated prompt.

### 4. Correct reply semantics

- Implement documented **session-scoped `always`**: an in-memory allow overlay
  keyed by session for the requested permission/patterns; repeat matching asks
  in the same session auto-allow, a new session prompts again, and nothing is
  written to disk.
- Keep `permanent` as the project-local `opencode.json` write and return the
  exact `path`/`error` (do not duplicate `BUG-050`'s fix here).
- Add a clear error for unsupported reply values; keep `once`/`reject`
  behavior unchanged.

### 5. All-session coverage dependency

- Link `BUG-084` as a hard dependency: child/subagent asks must install the
  permission ask callback so they are parked and visible in `GET /permission`,
  not silently auto-approved. This card must not claim all-ORT-session
  permission coverage until that is fixed.

## Non-Goals

- Building the Watchdog API, dashboard, relay, authorization, or audit
  (`CP-086`, `CP-087`).
- Adding ORT server authentication or exposing ORT beyond loopback.
- Persisting pending permission requests across server restarts.
- Adding vanilla OpenCode discovery/control or sharing vanilla session state.
- Fixing permanent-write reliability (`BUG-050`) or child ask routing
  (`BUG-084`) inside this card.

## Acceptance Criteria

- [ ] `opencode-modded-rust debug servers --json` lists every live ORT serve
      process on the host with workspace, bind host, port, base URL, pid/ppid,
      orphaned flag, and health; stale/orphaned entries are marked; vanilla
      `opencode` processes are never included.
- [ ] An external client can enumerate all ORT sessions on a server (roots,
      children/subagents, all workspaces/statuses) and all pending permission
      requests across those sessions, with session metadata joined by
      `session_id`.
- [ ] An external `POST /permission/{id}/reply` resolves the waiter, the TUI
      prompt clears and the tool continues/denies correctly, including during
      streaming; a request for a non-active session does not disturb the
      active session prompt.
- [ ] `always` is session-scoped in memory across matching requests, resets for
      a new session, and writes nothing; `permanent` still writes project-local
      config and returns `path`/`error`; tests cover all four replies.
- [ ] Child/subagent permission asks are visible to the API once `BUG-084`
      lands, and the docs state that dependency explicitly.
- [ ] API/discovery contract and loopback-only security boundary are documented
      in `docs/` with example commands.

## Recommended verification

- Rust unit/integration tests for JSON discovery, permission list/reply route
  behavior, session list/status coverage, `always` overlay, reject message, and
  external TUI reconciliation.
- Isolated server/workspace QA with two sessions (root + child) and two servers
  across workspaces: list all; resolve one `once`, one `reject`, one `always`;
  confirm the matching TUI closes/continues and unrelated prompts stay intact.
- Run `cargo test` for touched crates, `cargo fmt --all -- --check`, clippy,
  and a live check of the installed artifact.
- Confirm a vanilla `opencode` process present on the same host is ignored by
  discovery.

## Related Items

- `BUG-084` - child/subagent permission asks must reach the server list.
- `BUG-050` - permanent-allow config write reliability.
- `FEAT-027` - permanent-allow option, config, and session-scoped semantics.
- `CLI-011` - Watchdog-compatible local web server launch contract.
- `START-026` - permission allow/deny config precedence and merge semantics.
- Watchdog `CP-086` - discover all live ORT sessions/servers across systems.
- Watchdog `CP-087` - pending ORT permission dashboard and remote resolution.
