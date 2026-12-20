---
id: "FEAT-105"
title: "Close active ORT TUI session via server close event (Ctrl-D equivalent)"
priority: "P1"
type: "feature"
area: "FEAT"
spec: ""
status: "qa"
created: "2026-12-19"
updated: "2026-12-19"
---

# Close active ORT TUI session via server close event (Ctrl-D equivalent)

## Summary

Add a controlled force-close path for a live ORT session so Watchdog can offer
a `Close session` button that ends the owning ORT TUI like Ctrl-D. A server
endpoint validates the root session, stops active work, asks the attached TUI to
exit through its existing clean exit path, and guarantees server teardown even
if the TUI event is missed.

This is required for Watchdog `CP-125`. The existing abort endpoint
(`POST /session/{id}/prompt/abort`) already implements Stop/abort and is not
changed by this card.

## Context / Evidence (2026-12-19)

- Mobile TestFlight live chat session
  `ses_2c4f1e3ddb5d4e83a88690f5ba56a378` on `matrillobase1` finished with
  `finish: stop` after the standards close helper failed to resolve an OpenCode
  ancestor; the ORT TUI/server stayed alive and Watchdog kept showing an
  editable composer.
- ORT currently has no external way to end the running TUI: Ctrl-D in
  `crates/opencode-tui/src/app/app.rs` sets `AppState::Exiting`, the run loop
  returns `TuiExit::Exit`, and `crates/opencode-cli/src/main.rs` tears down the
  local server scope/children. `POST /session/{id}/abort` only cancels the
  active run; it does not exit the TUI.
- The server already broadcasts events on `/event`, and the TUI already
  consumes that stream (`spawn_server_event_listener` /
  `forward_server_event` in `app.rs`) and exits on `CustomEvent::ServerLost`.

## Refined Design (2026-12-19)

### ORT server endpoint

- Add `POST /session/{id}/close` to `session_routes()` in
  `crates/opencode-server/src/routes.rs`.
- Validation:
  - unknown session id -> existing `ApiError::SessionNotFound(id)` (404);
  - child/subagent session (`parent_id`/`parentID` set) -> reject with 409/400
    (only the active root TUI session may be force-closed);
  - repeated close for the same session is idempotent while shrinking/closing:
    return `ok: true, closing: true` rather than corrupting state.
- Handler behavior:
  - Stop active work using the existing internal abort path
    (`abort_active_session_prompt`) so an in-flight run/tool and queued prompts
    are cancelled and pending questions are rejected before exit; do not delete
    or archive persisted session/transcript data.
  - Broadcast on the existing server event channel:
    `{ "type": "tui.exit", "sessionID": "<id>" }`.
  - Return JSON `{ "ok": true, "closing": true, "session_id": "<id>" }` with
    HTTP 200.
- Guarantee teardown even if the TUI event is missed:
  - After the response is sent, schedule a bounded fallback close
    (`ORT_TUI_CLOSE_GRACE_MS`, default e.g. `1500` ms). If the server is still
    running when it fires, invoke the existing graceful server shutdown cleanup
    (shutdown plugins/children, stop accepting work) and terminate the server
    process so the TUI's existing `ServerLost` listener also exits the TUI.
  - Factor the fallback behind a testable shutdown seam so unit tests do not
    terminate the test process; cancel the timer when the server stops normally.
- Do not expose the endpoint off-loopback; it remains an ORT local HTTP route
  reached only through the existing Watchdog SSH relay.

### TUI exit on event

- Extend `crates/opencode-tui/src/event.rs` with a custom/state change such as
  `StateChange::SessionCloseRequested { session_id: String }`.
- In `forward_server_event` (`app.rs`), parse `type: "tui.exit"` plus
  `sessionID` and emit that state change. Ignore malformed/missing ids.
- In `handle_event`, when `SessionCloseRequested` matches the TUI's active
  session (`self.active_session_id` / current session route), set
  `self.state = AppState::Exiting` exactly like the Ctrl-D branch, so the
  existing `TuiExit::Exit` cleanup stops the local server scope and children and
  prints the normal resume hint. Ignore events for a different session so one
  session's close request can never close another session's TUI.
- Keep existing Ctrl-D, detach, and server-lost behavior unchanged.

## Scope

- `crates/opencode-server/src/routes.rs` close route, event broadcast, abort
  cleanup, fallback shutdown seam, and tests.
- `crates/opencode-tui/src/event.rs` and `crates/opencode-tui/src/app/app.rs`
  event parsing/state handling/tests.
- Docs describing the close endpoint semantics and that session data is
  preserved/resumable.

## Non-Goals

- Changing or replacing the abort endpoint or its cancellation semantics (Stop/
  abort stays `POST /session/{id}/prompt/abort` per `CP-125`).
- Deleting, archiving, or modifying persisted transcripts.
- Adding SSE/WebSocket streaming or a Watchdog direct-to-ORT port path.
- Killing arbitrary non-ORT host processes; this only tears down the exact ORT
  TUI/server serving the validated session.

## Acceptance Criteria

- [ ] `POST /session/{id}/close` rejects unknown/child sessions and returns
      `{ok:true, closing:true, session_id}` for an existing root session.
- [ ] Close cancels active run/tool work and queued prompts via the existing
      abort path without deleting session data.
- [ ] Server broadcasts `tui.exit` with the exact session id; the TUI exits via
      the same clean path as Ctrl-D only when that session is its active
      session, and ignores mismatched ids.
- [ ] If the TUI does not exit from the event, the fallback terminates the
      server after the bounded grace so the TUI's existing server-lost path ends
      the session; no server/plugin-host/bash children remain.
- [ ] `cargo test -p opencode-server --lib`, `cargo test -p opencode-tui --lib`,
      and relevant CLI tests pass; formatting/clippy pass for touched crates.

## Verification

- Rust tests:
  - `cargo test -p opencode-server --lib`
  - `cargo test -p opencode-tui --lib`
  - `cargo test -p opencode-cli`
  - `cargo fmt --all -- --check`
- Live QA on `matrillobase1` with a disposable live ORT TUI session:
  - `curl -X POST http://127.0.0.1:<port>/session/<id>/close` returns
    `{ok:true, closing:true}`;
  - TUI exits cleanly, local server + plugin-host/tool children exit, persisted
    session remains and can be resumed in ORT;
  - confirm a mismatched/non-active session id does not close the TUI.

## Dependencies

- Existing server event broadcast (`/event`), TUI event listener, and
  `TuiExit::Exit` local-server cleanup in `opencode-cli`.
- Watchdog `CP-125` consumes this route over the SSH relay.
- Standards `STD-243` fixes the separate agent-invoked close helper.

## Overlap / Coordination

- ORT `FEAT-104` (H-030) also edits
  `crates/opencode-server/src/routes.rs`. Implement/merge `FEAT-104` and
  `FEAT-105` sequentially on `development` (or rebase cleanly) instead of
  parallel uncoordinated edits to the same file.
- Tracking/coordination: standards `STD-244`; Watchdog `CP-125`.

## Related Items

- Watchdog `CP-125` - live chat stop/abort and Close session UI/backend
- Watchdog `CP-112` / `CP-113` - session chat relay and live chat UI
- Watchdog `H-030` / `CP-123` / `CP-124` / ORT `FEAT-104` - overlapping files
- Standards `STD-243` - fix `close-current-session.sh` ancestor resolution
- Standards `STD-244` - cross-repo stop/close coordination card

## Implementation Evidence (2026-12-19)

- Branch: `feature/feat-105-close-ort-tui-session` (from `development`).
- Server (`crates/opencode-server/src/routes.rs`, `server.rs`, `Cargo.toml`):
  `POST /session/{id}/close` validates root session (404 unknown, 400 child),
  aborts active/queued work through `abort_active_session_prompt`, broadcasts
  `tui.exit` with `sessionID`, schedules one bounded fallback
  (`ORT_TUI_CLOSE_GRACE_MS`, default 1500 ms) behind an injectable shutdown
  hook, and cancels pending fallback timers when the server stops normally.
  Session data is preserved.
- TUI (`crates/opencode-tui/src/event.rs`, `app/app.rs`): parses `tui.exit`
  into `StateChange::SessionCloseRequested` and sets `AppState::Exiting` only
  when the requested id matches the active session; mismatched/malformed ids
  are ignored.
- Docs: `docs/opencode-server.md`, `docs/opencode-tui.md`.
- Verification run on `matrillobase1`:
  - `cargo test -p opencode-server --lib` -> 114 passed, 0 failed
  - `cargo test -p opencode-tui --lib` -> 348 passed, 0 failed
  - `cargo test -p opencode-cli` -> 58 passed, 0 failed
  - `cargo fmt --all -- --check` -> clean
  - `cargo clippy -p opencode-server -p opencode-tui --all-targets` ->
    completed; only pre-existing workspace warnings (strict `-D warnings`
    blocked by pre-existing `opencode-types`/`opencode-plugin` lints).
- Remaining H-031 step 5 live QA on a disposable ORT TUI session: verify
  `POST /session/<id>/close` returns `{ok:true,closing:true}`, TUI/server/
  children exit cleanly, persisted session resumes, mismatched/non-active id
  does not close the TUI.

## Merge Evidence (2026-12-19)

- PR #301 opened against `development`, CI all green (`fmt`, `check`,
  `clippy`, `test`, `native (ubuntu-22.04)`), merged as `c303209`
  (merge commit; implementation commit `1ff707f`).
- Merged feature branch deleted locally and remotely after merge.
- Implementation now on `development`; live disposable-session QA remains H-031
  step 5 before lane move.


## Live QA Evidence (2026-12-19)

- Built development binary `0.1.23` from clean detached worktree at commit
  `683ce15` (includes FEAT-105 merge `c303209` / implementation `1ff707f`):
  `CARGO_TARGET_DIR=/home/matrillo/apps/opencode-modded-rust/target cargo build -p opencode-cli --bin opencode-modded-rust --no-default-features`.
- Disposable ORT TUI on `matrillobase1`: workspace
  `/home/matrillo/h031-qa/workspace`, data dir `/home/matrillo/h031-qa/data`,
  TUI PID `772144`, local `serve` child PID `772204` on port `3199`, session
  `ses_e83ac94c677447f7acdf8216e8113819` (created via `tui --model
  opencode-go/deepseek-v4.1-flash --port 3199 --prompt ...`).
- Mismatched/non-active id:
  `curl -X POST -H "Content-Type: application/json" -d "{}" http://127.0.0.1:3199/session/ses_mismatched_h031/close`
  -> HTTP `404` `{"error":{"message":"Session not found: ses_mismatched_h031","type":"session_not_found"}}`;
  TUI PID `772144` and server PID `772204` remained alive.
- Valid close:
  `curl -X POST -H "Content-Type: application/json" -d "{}" http://127.0.0.1:3199/session/ses_e83ac94c677447f7acdf8216e8113819/close`
  -> HTTP `200` `{"closing":true,"ok":true,"session_id":"ses_e83ac94c677447f7acdf8216e8113819"}`.
  TUI PID `772144` and server PID `772204` exited, exit file recorded `EXIT:0`,
  and all six `plugin-host.ts` child PIDs (`772259`, `772489`, `772554`,
  `772610`, `772696`, `772775`) were gone.
- Persisted session/resume: launched a fresh TUI with
  `--session ses_e83ac94c677447f7acdf8216e8113819 --port 3200`; GET
  `/session/<id>` returned id `ses_e83...`, title
  `**"Dry-Run Close-Session Script Request"**`, directory
  `/home/matrillo/h031-qa/workspace`; closing the resumed session returned
  HTTP `200` `{"closing":true,"ok":true,...}` and `EXIT:0`.
- Home disk evidence from a second run with a disposable session confirmed the
  same clean close path (no TUI/server/tool children remained).
