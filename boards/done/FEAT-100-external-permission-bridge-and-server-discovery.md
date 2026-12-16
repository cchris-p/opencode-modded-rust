---
id: "FEAT-100"
title: "Watchdog permission bridge contract for ORT (all ORT sessions, ORT only)"
priority: "P1"
type: "feature"
area: "FEAT"
spec: ""
status: "done"
created: "2026-12-15"
updated: "2026-12-16"
---

# Watchdog permission bridge contract for ORT (all ORT sessions, ORT only)

## Summary

Provide the minimal ORT-side contract so Watchdog can show and resolve pending
ORT permission requests across **all ORT sessions**, with the reply resolving the
same prompt in the ORT TUI session.

ORT only: no vanilla `opencode` process, server, store, or session is in scope.

## Scope

- **Harness:** ORT only (`opencode-modded-rust` / `scopemux-code`, ORT session
  store). Never detect, query, or fall back to vanilla `opencode` or
  `opencode serve --service`.
- **All ORT sessions:** every live ORT server must be discoverable, and each
  server's pending permission requests must cover all sessions on that server
  (root and child/subagent sessions, all workspaces), not only the session
  currently selected in the TUI. No general session inventory, status dashboard,
  history, or archive surface is required.
- **Minimal discovery:** extend `opencode-modded-rust debug servers` with a JSON
  mode listing **every live ORT serve process on the host**, across all
  workspaces, including detached/orphaned servers. Minimal fields:
  `pid`, `ppid`, `orphaned`, `workspace`, `bind_host`, `port`, `base_url`,
  `healthy` (no env/secrets/transcripts). Parse `--port`/`--hostname`, probe
  `/health` with a short timeout, and keep human output unchanged.
- **Permission API contract:** document and keep the existing loopback API:
  - `GET /permission` -> pending requests for all sessions on that server
    (`id`, `session_id`, `permission`, `patterns`, `tool`, `input`, `message`);
  - `POST /permission/{id}/reply` with
    `{"reply":"once"|"reject"|"permanent","message"?}` -> resolves the waiter
    and returns `{ok, path?, error?}`;
  - `GET /session/{id}` for display context (title/directory/workspace) only
    when a pending request references it.
- **TUI reconcile:** make an external reply clear the matching TUI prompt and
  unblock/deny the tool deterministically, including while a turn is streaming
  (handle `permission.replied` or trigger an immediate pending-permission sync).
  Resolving one session's request must not clear another session's prompt.
- **Reply actions for the Watchdog MVP:** `once`, `reject`, `permanent`
  (existing project-local `opencode.json` write; return `path`/`error` and keep
  `BUG-050` linked). The broken session-scoped `always` behavior is not required
  for the streamlined Watchdog flow and should not be offered by Watchdog.
- **All-session asks:** child/subagent asks must be visible in `GET /permission`
  once `BUG-111` installs the ask callback there; this card links that defect
  rather than duplicating it.

## Current evidence

- Server routes already exist at
  `crates/opencode-server/src/routes.rs:7176` (`permission_routes`), with
  `PermissionRequestInfo` at `:7183` and reply resolution/broadcast at
  `:7278-7379`. `GET /permission` is server-wide (all sessions/workspaces).
- TUI sync already calls `list_permissions()` via
  `sync_pending_interactions` (`crates/opencode-tui/src/app/app.rs:4260`), but
  the event forwarder (`app.rs:6450`) does not explicitly handle
  `permission.replied`.
- TUI starts a fresh loopback `serve` per TUI
  (`crates/opencode-cli/src/main.rs:1270`, `:1440`); `debug servers` currently
  prints only human-readable pid/ppid/orphaned/cwd/args (`main.rs:5795`).
- `same_exe` already recognizes `opencode-modded-rust`/`scopemux-code`
  (`crates/opencode-cli/src/server_lifecycle.rs:238`).
- Related defects: `BUG-111` (subagent asks currently auto-approved/not in
  permission list), `BUG-050` (permanent-allow write failures).

## Non-Goals

- Building the Watchdog relay, API, dashboard, auth, or audit (`CP-086`,
  `CP-087`).
- Generic ORT session inventory/status/history/archive surfaces.
- ORT server authentication or exposing ORT beyond loopback.
- Persisting pending permission requests across server restarts.
- Vanilla OpenCode support or shared vanilla/ORT session handling.

## Acceptance Criteria

- [ ] `opencode-modded-rust debug servers --json` lists every live ORT serve
      process on the host with workspace, bind host, port, base URL, pid/ppid,
      orphaned flag, and health; vanilla `opencode` processes never appear.
- [ ] `GET /permission` returns pending asks from all ORT sessions on a server
      (including multiple workspaces and child sessions once `BUG-111` lands),
      and `GET /session/{id}` supplies display context for a pending request.
- [ ] An external `POST /permission/{id}/reply` (`once`, `reject`, `permanent`)
      resolves the waiter, clears the matching TUI prompt, and continues/denies
      the tool, including during streaming; unrelated session prompts stay
      intact.
- [ ] `permanent` surfaces the target config `path`/`error`; tests cover all
      three replies; docs describe the loopback-only contract and ORT-only rule.

## Recommended verification

- Rust unit/integration tests for JSON discovery, permission list/reply,
  `permanent` path/error, and external TUI reconciliation.
- Isolated server/workspace QA with multiple ORT sessions/servers: list pending
  asks, resolve one `once`, one `reject`, one `permanent`; verify the matching
  TUI prompt closes and a vanilla `opencode` process on the host is ignored.
- Run `cargo test` for touched crates, `cargo fmt --all -- --check`, clippy, and
  a live check of the installed artifact.

## Delivery decisions (2026-12-15)

- **Permanent allow stays in scope.** ORT `BUG-050` is fixed first in this
  branch (atomic temp+fsync+rename project config write, serialized writers,
  parse errors surfaced without clobbering, resolved workspace directory
  required with no CWD fallback). Watchdog may expose `permanent` and surface
  `path`/`error`; the broken session-scoped `always` flow is not offered.
- **Subagent asks:** `BUG-111` landed on `development` (PR #276), so child asks
  are included in all-session coverage now. Watchdog needs no API change because
  `GET /permission` is server-wide and includes child sessions; the TUI
  external-reply reconcile also refreshes an active parent when the replied
  request belongs to a descendant session.
- **Relay path:** dedicated OpenBao-managed service SSH identity/config
  (`secret/standards/ssh/watchdog-relay`, standards `utilities/watchdog-ssh-relay`),
  provisioned and rendered for reporting systems; archive-host identity is not
  reused.

## Implementation evidence (2026-12-15)

- `debug servers --json` lists live ORT serve processes only (vanilla excluded)
  with pid/ppid/orphaned/workspace/bind_host/port/base_url/healthy; health is a
  bounded `/health` probe; human output format kept.
- TUI handles `permission.replied` with an immediate active-session pending sync
  (works while streaming/coalesced); unrelated sessions and sibling same-session
  requests stay intact.
- ORT `BUG-050` fixed in `update_config` / `reply_permission`; tests cover
  missing/invalid/relative targets, atomic write, concurrent writers, and
  preserving unrelated keys.
- Contract documented in `docs/ort-watchdog-permission-bridge.md`.

## Related Items

- `BUG-111` - child/subagent permission asks must reach the server list.
- `BUG-050` - permanent-allow config write reliability.
- `FEAT-027` - permanent-allow option and project-local config contract.
- `CLI-011` - Watchdog-compatible local web server launch contract.
- Watchdog `CP-086` - Watchdog relay for ORT pending permission requests.
- Watchdog `CP-087` - Watchdog ORT pending permission approval panel.

## QA verification (2026-12-15)

- Package tests: `opencode-config` (72+5), `opencode-cli server_lifecycle::tests`
  (25), `opencode-tui` permission reply tests, `opencode-server`
  permission_grant_tests; `cargo fmt --all -- --check`; PR #277 CI (fmt, check,
  clippy, test, native) passed.
- Live QA on `matrillobase1`: two ORT TUIs in separate workspaces triggered
  `external_directory` asks; one vanilla `opencode` session was present; Watchdog
  completed API resolved one ask (`once`, audit #1) and the matching TUI prompt
  cleared + tool resumed, while the second TUI prompt stayed; Watchdog listed
  only the remaining ask and never listed vanilla. Second ask rejected via
  Watchdog (`reject`, audit #2) cleared its TUI prompt.
- Follow-up: descendant-session external-reply reconcile + test added after
  BUG-111 landed.

## Production verification (2026-12-16)

- Release v0.1.20 prepared from commit `2e5ece3` and merged into `main` as
  `6634276ce6149015124c70f1c2abd085d0ad2caf` via release PR #286 (includes
  FEAT-100, BUG-050, BUG-111, and the concurrent BUG-113 PR #287). Linux/macOS
  CLI + native bundles, checksums, and manifest published; self-hosted fallback
  and publish succeeded.
- Fleet deploy verified `6634276` on `jasper`, `webapps`, `matrillobase1`,
  `matrillosub1`, `j8rsxy`, and `xp-farmer`; inactive `webappssub1`/
  `webappssub2`/`moldavite` skipped; unreachable `matrillosub2` and
  `panda-express` recorded in the deploy report. Installed binary reports
  `0.1.20` and `debug servers --json`.
- Production Watchdog relay probe succeeded on reporting systems with
  `matrillosub2` offline timeout isolated as expected.
- Live QA through the deployed production Watchdog with the released binary: two
  scratch ORT TUIs triggered asks, a vanilla `opencode` session was present and
  excluded from the payload; `once` cleared only the matching TUI prompt and
  resumed the tool; `reject` cleared the second; both attempts audited; scratch
  resources removed.
