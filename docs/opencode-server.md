# opencode-server

`opencode-server` provides HTTP/SSE/WebSocket APIs and bridges CLI, TUI, and external systems.

## Responsibilities

- Expose unified API routes
- Manage sessions, config, providers, MCP, permissions, files, and search
- Provide event stream and TUI control endpoints
- Handle OAuth callbacks, PTY, and workspace operations

## Route groups (selection)

As in `crates/opencode-server/src/routes.rs`:

- Base: `/health`, `/event`, `/path`, `/vcs`
- Session: `/session/*`
- Provider: `/provider/*`
- Config: `/config/*`
- MCP: `/mcp/*`
- File: `/file/*`
- Search: `/find/*`
- Permission: `/permission/*`
- Project: `/project/*`
- PTY: `/pty/*`
- TUI control: `/tui/*`
- Experimental: `/experimental/*`
- Plugin auth: `/plugin/*`

## Module structure

- `server.rs` – Server startup and lifecycle
- `routes.rs` – Route definitions and handlers
- `oauth.rs` / `mcp_oauth.rs` – OAuth flow
- `pty.rs` – Terminal session bridge
- `worktree.rs` – Workspace operations

## External Supervision Contract

Watchdog and other external supervisors should start ORT with `opencode-modded-rust serve`, not by depending on TUI-only launcher state.

- Launch command: `opencode-modded-rust serve --cwd <workspace> --hostname 127.0.0.1 --port <port> --startup-json`
- Startup discovery: parse the single startup JSON line emitted by the CLI for `pid`, `url`, `health_url`, and `workspace`.
- Readiness: poll `health_url` (`GET /health`) until it succeeds before exposing the server as usable.
- Stop: terminate the supervised child process or process group. For a live TUI-owned session, `POST /session/{id}/close` is the controlled close path (see below); it is not a general substitute for supervising the `serve` child process.
- Reuse: this launch path starts the requested local server process and does not silently attach to an unrelated stale TUI server.

## Session status (`GET /session/status`)

`GET /session/status` returns a `HashMap<String, SessionStatusInfo>` keyed by session id for every session
the server lists.

- `status`: resolved run state (`busy`, `queued`, `retry`, or the lifecycle label such as `active` when idle).
- `idle` / `busy`: boolean mirrors of the run state. `busy` is true for `busy`, `queued`, and `retry`.
- `attempt` / `message` / `next`: retry metadata (`retry` runs only).
- `position` / `depth`: queue metadata (`queued` runs only).
- `loading` (`FEAT-104`): always serialized boolean. True only when the session's resolved run state is
  non-idle **and** no pending permission or question request exists for the session or any descendant
  (`task`) session. It is false when idle, parked awaiting permission/question, or after a resolved input
  re-activates the run. It is computed after the in-memory status and durable `session_run_repo` merge are
  finalized, so durable merged runs participate.

Pause semantics: when a run is parked on a permission or question, `busy` stays true but `loading` is
false until the input is resolved; the run then becomes `loading` again. Rejected/exhausted prompts still
leave a terminal assistant message (`finish_reason=error`, `Provider error: ...`) and return the session to
idle rather than leaving a stuck `busy`.

## Live Session Force-Close (`FEAT-105`)

`POST /session/{id}/close` closes an active root ORT session while preserving its
stored transcript for later resume.

- Validation: an unknown session id returns `404` (`SessionNotFound`); a child
  or subagent session (`parent_id` set) is rejected with `400` (only active root
  TUI sessions may be closed). Repeated close requests for the same root session
  are idempotent and return `{ "ok": true, "closing": true, "session_id": "<id>" }`.
- Behavior: cancels active run/tool work, rejects pending questions, and clears
  queued prompts through the existing abort path; then broadcasts
  `{ "type": "tui.exit", "sessionID": "<id>" }` on `/event`.
- TUI: parses `tui.exit` and exits through the same clean Ctrl-D path only when
  the `sessionID` matches its active session; mismatched ids are ignored. Stored
  session data is never deleted or archived by close.
- Fallback: after `ORT_TUI_CLOSE_GRACE_MS` (default `1500` ms) the server shuts
  down plugin hosts and terminates its process if the TUI did not exit, so the
  TUI's ServerLost path ends it. The fallback hook is injectable for tests and
  pending timers are cancelled when the server stops normally.
- This endpoint remains loopback-only local HTTP reached through the existing
  Watchdog SSH relay; no direct browser-to-ORT port or streaming transport is
  added.

## Development notes

- Define input/output models before adding routes and handlers
- Avoid blocking (I/O, DB, network) on high-concurrency paths
- Keep CLI/TUI call sites in sync when changing APIs

## Validation

```bash
cargo check -p opencode-server
```
