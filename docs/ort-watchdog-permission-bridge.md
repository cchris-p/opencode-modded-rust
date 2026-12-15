# ORT Permission Bridge Contract (FEAT-100)

This document is the minimal ORT-side contract used by Watchdog (`CP-086` /
`CP-087`) to list and resolve pending ORT permission requests. It is **ORT
only**: never detect, query, or fall back to vanilla `opencode` processes,
servers, stores, or sessions.

## Discovery: `debug servers --json`

`opencode-modded-rust debug servers --json` prints a JSON array of every live
ORT `serve` process on the host, across all workspaces, including detached and
orphaned servers. Human-readable output is unchanged apart from excluding
non-ORT processes.

Each entry contains:

| field | meaning |
| --- | --- |
| `pid`, `ppid` | process identity |
| `orphaned` | parent is init/gone |
| `workspace` | process working directory |
| `bind_host`, `port` | parsed `--hostname`/`--port` (defaults `127.0.0.1`, `3000`; `--mdns` maps loopback to `0.0.0.0`) |
| `base_url` | loopback-friendly HTTP base URL for the server |
| `healthy` | short-timeout `GET /health` succeeded |

No environment values, secrets, arguments, or transcript content are emitted.
Vanilla `opencode` processes are never listed.

## Loopback permission API

- `GET /permission` — pending requests across all sessions on that server:
  `id`, `session_id`, `permission`, `patterns`, `tool`, `input`, `message`.
- `GET /session/{id}` — display context (`title`, `directory`) for a pending
  request's session.
- `POST /permission/{id}/reply` — body
  `{"reply":"once"|"reject"|"permanent","message"?}`; resolves the waiter and
  returns `{ok, path?, error?}`.

`once` and `permanent` approve the waiting tool; `reject` returns
`PermissionDenied` (with optional message). `permanent` writes the exact-pattern
rule atomically into the workspace `opencode.json` and returns its `path` (or a
surfaced `error` naming the path/reason). The broken session-scoped `always`
behavior is not part of the Watchdog flow.

## External reply reconciliation

The server broadcasts `permission.replied` with `requestID` and `sessionID` and
`session.updated`. The TUI handles `permission.replied` by immediately
refreshing pending prompts for the matching active session, including while a
turn is streaming and full transcript syncs are coalesced. Replies for another
session do not clear the active session's prompt, and one reply only removes
that request (other same-session requests remain visible).

## Subagent gap

Child/subagent permission asks are currently auto-approved (`BUG-111`) and
therefore do not reach `GET /permission`/the TUI today. Once BUG-111 installs
the child ask callback (and descendant-inclusive TUI aggregation), those asks
will appear through the same server-wide `/permission` contract without a
Watchdog API change. The Watchdog MVP covers every ask that reaches
`GET /permission` today.

## Permanent-allow reliability (BUG-050)

Project config writes are serialized in-process and written atomically
(temp file in the workspace directory + fsync + rename). An unresolvable,
relative, missing, or unwritable workspace directory fails with the path and
reason in the reply `error`; ORT never falls back to the server CWD and never
silently resets an unparsable existing `opencode.json`.
