---
id: "FEAT-100"
title: "External permission-request bridge and live server discovery for Watchdog"
priority: "P1"
type: "feature"
area: "FEAT"
spec: ""
status: "todo"
created: "2026-12-15"
updated: "2026-12-15"
---

# External permission-request bridge and live server discovery for Watchdog

## Summary

ORT already has the server-side permission primitives an external control plane
needs: each `serve` process exposes `GET /permission` for pending requests and
`POST /permission/{id}/reply` to answer them, and the TUI reconciles from that
server state. What is missing is a supported, discoverable contract for an
external operator surface such as Watchdog to find live TUI-launched ORT
servers and reliably resolve their permission prompts.

The immediate goal is to let the operator see and answer pending permission
requests from Watchdog without attaching to each TUI, while keeping the ORT
server loopback-only and making sure a reply from Watchdog resolves the same
prompt in the TUI session.

## Current evidence

- Server permission API:
  - `crates/opencode-server/src/routes.rs:7176` (`permission_routes`) mounts
    `GET /permission` and `POST /permission/{id}/reply`.
  - `PermissionRequestInfo` carries `id`, `session_id`, `permission`,
    `patterns`, `tool`, `input`, and `message` (`routes.rs:7183`).
  - Replies accept `once`, `always`, `reject`, and `permanent`; the reply
    waiter is resolved server-side and `permission.replied` plus a
    `session.updated` (`source: permission.reply`) event are broadcast
    (`routes.rs:7278-7379`).
- TUI reconciliation:
  - `sync_pending_interactions` fetches `list_permissions()` and rebuilds the
    prompt (`crates/opencode-tui/src/app/app.rs:4260`), and is also driven by
    `session.updated` events.
  - The TUI event forwarder currently maps `session.updated` and a few other
    event types (`app.rs:6450`); `permission.replied` itself is not handled
    directly, so clearing depends on the accompanying `session.updated` or the
    next sync.
- Discovery:
  - `ort` starts a fresh local `serve` per TUI (`crates/opencode-cli/src/main.rs:1270`,
    `:1440`) on a loopback port; `debug servers` lists local serve processes
    and their args/cwd (`main.rs:5795`) but has no JSON/discovery contract and
    does not expose the server URL or session/workspace identity for an
    external consumer.
- Reply semantics gap:
  - `always` is accepted by the route, but the server ask callback only applies
    a durable/session rule for `permanent` (`routes.rs:4963-5060`, `:7305`);
    `always` currently behaves like `once` instead of the documented
    session-scoped grant (`FEAT-027`).
- Related open defects that affect the bridge:
  - `BUG-084` - child/subagent permission asks are currently not surfaced /
    auto-approved because only the main runner installs the permission ask
    callback. A dashboard can only show asks that reach the server list.
  - `BUG-050` - permanent-allow project config writes can fail intermittently;
    the bridge must surface the reply response `path`/`error` honestly.

## Scope

- Stabilize and document the external permission API contract:
  - Keep `GET /permission` (all pending requests for the server, including
    `session_id`, workspace/directory context where available) and
    `POST /permission/{id}/reply` (`{reply, message?}` ->
    `{ok, path?, error?}`).
  - Add focused integration tests proving an external reply unblocks the
    waiting tool call and a TUI attached to the same server closes/updates the
    prompt without a local keypress.
- Make the TUI reconcile external resolutions deterministically:
  - Handle `permission.replied` in the TUI event forwarder/reducer (or trigger
    an immediate `sync_pending_interactions`) so a reply from another client
    clears the prompt promptly, including while the turn is streaming.
  - Keep `pending_permissions` and `awaiting_input` consistent when the last
    request is resolved externally.
- Add a machine-readable live-server discovery contract:
  - Extend `debug servers` with a JSON mode (or a dedicated read-only command)
    that returns each local ORT server's pid, parent/owner pid, bind host/port,
    base URL, workspace/cwd, start time, and whether it is reachable/healthy.
  - Include live session ids/titles if cheaply obtainable, or document that
    callers join via the server's session API.
  - Exclude stale/orphaned processes or mark them clearly; never include
    secrets or environment values.
- Clarify reply semantics for external clients:
  - Implement the documented session-scoped `always` behavior (or explicitly
    reject it with a clear error if it is not supported; do not silently treat
    it as `once`).
  - Keep `permanent` as project-local config write and return the exact config
    path/error; link `BUG-050` for the write hardening rather than duplicating
    that fix here.
- Keep the server loopback-only: discovery is a local process/file/command
  contract; external control planes reach it through an existing local relay
  or SSH tunnel, never by exposing the ORT HTTP port publicly or to the
  tailnet directly.

## Non-Goals

- Building the Watchdog dashboard, authorization, audit, or UI (owned by
  Watchdog cards).
- Moving ORT server authentication into ORT; the server remains a trusted
  localhost process.
- Persisting pending permission requests across server restarts (they are
  in-memory waiter state).
- Re-fixing child/subagent ask routing (`BUG-084`) or permanent config write
  reliability (`BUG-050`) beyond the integration contract.

## Acceptance Criteria

- `opencode-modded-rust debug servers --json` (or equivalent documented
  command) reports every live local ORT server with workspace, host, port,
  pid/ppid, and health without leaking secrets; stale/orphaned entries are
  marked or excluded.
- An external client can list pending requests via `GET /permission`, reply
  via `POST /permission/{id}/reply`, and the affected TUI session clears the
  prompt and resumes/rejects the tool action accordingly.
- External reply while a turn is streaming reconciles promptly (no stuck
  prompt or stale `awaiting_input`), verified by an automated test and a live
  two-client check.
- `always` has the documented session-scoped effect across repeated requests
  in one session (and does not persist across sessions); `permanent` still
  writes project-local config and returns the path/error from the reply.
- API contract and discovery command are documented in `docs/` with curl/
  command examples and the loopback-only security boundary.

## Recommended verification

- Rust unit/integration tests for permission routes, external reply waiter
  resolution, `always` semantics, and JSON discovery output.
- Isolated server/workspace QA: create a pending permission ask, list it from
  a second client, reply `once`, `reject`, and `always`; confirm the TUI prompt
  closes and the tool proceeds/denies.
- Run `cargo test` for the touched crates plus `cargo fmt --all -- --check`
  and clippy; live-check the installed artifact against the running TUI.

## Related Items

- `BUG-084` - pending question/permission prompt display and subagent callback
  coverage.
- `BUG-050` - permanent-allow config write failures.
- `FEAT-027` - permanent-allow option and project-local config contract.
- `CLI-011` - Watchdog-compatible local web server launch contract.
- `START-026` - permission allow/deny config precedence and merge semantics.
- Watchdog `CP-086` - discover live TUI-launched ORT servers across systems.
- Watchdog `CP-087` - pending permission dashboard and remote resolution.
