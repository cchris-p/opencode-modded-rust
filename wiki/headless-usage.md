# Headless ORT Usage

## Purpose

How to use `opencode-modded-rust` without the TUI: start or attach to a server,
send and continue prompts, read chat outputs, and drive a detached server from
scripts or another terminal.

This is the practitioner guide. `wiki/agent-debugging-without-tui.md` explains
*why* the server/session path is the canonical non-TUI runtime and how it is used
for QA. `wiki/cli-surface.md` is the normative reference for the `CLI-*` task
surface and the TUI launch/detach/attach lifecycle. This document is the
day-to-day how-to and defers to those for direction.

Throughout, `ort` means the `opencode-modded-rust` binary. From the repo root use
`./target/debug/opencode-modded-rust` (or `cargo run -p opencode-cli --`) so the
project build runs instead of another OpenCode on `PATH`.

## Three headless modes

| Mode | Command | Needs a server? | Persists to session DB? | Use it for |
|------|---------|-----------------|--------------------------|------------|
| In-process one-shot | `ort run "..."` | No | No | Quick throwaway prompt, streamed to stdout |
| Server | `ort serve` (or `ort web`) | It *is* the server | Yes | Long-lived/detached engine the TUI also uses |
| Server client | `ort task ...`, `ort run --attach ...` | Yes | Yes (via server) | Send/continue prompts and read outputs with no TUI |

Two facts drive the rest of this guide:

1. `ort task` and `ort run --attach` **do not spawn a server**. They talk to an
   already-running one; if it is unreachable they error out.
2. A bare `ort run "..."` is self-contained. Session flags (`-c`, `-s`, `--fork`,
   `--share`) are **ignored** unless `--attach <server>` is also passed, and it
   does not write to the session DB, so `session list` will not show it.

## Start (or find) a server

```bash
ort serve --port 3000 --hostname 127.0.0.1
```

- `--port 0` (the default) means port `3000`.
- `serve` runs in the foreground until SIGTERM/Ctrl-C; it does not daemonize.
- Set `OPENCODE_SERVER_PASSWORD` if reachable beyond loopback; otherwise it prints
  `Warning: OPENCODE_SERVER_PASSWORD is not set; server is unsecured.`
- Health check: `curl -s http://127.0.0.1:3000/health` → `{"status":"ok",...}`

Background it when you want it to outlive the terminal:

```bash
tmux new-session -d -s ort-server 'ort serve --port 3000'
# or
nohup ort serve --port 3000 >/tmp/ort-serve.log 2>&1 &
```

Lifecycle notes:

- A server launched **directly** with `serve`/`web`/`acp` has no owner and
  survives its launcher.
- A server the **TUI** spawned is tied to the TUI and is killed if the TUI dies
  or crashes, *unless* `/detach` was run first. `/detach` leaves the server up
  and prints a reattach command plus its URL.
- The TUI picks the first free port at or above `3000`, so a detached server may
  **not** be on 3000. Use the URL it prints.

`ort web --port 3000` is the same server plus a browser UI.

## Point the CLI at the server

```bash
ort task target select --server http://127.0.0.1:3000
ort task target show
ort task target list --server http://127.0.0.1:3000
ort task target clear
```

The selection is stored in `.opencode/task-target.json` under the current
directory (per workspace). `task new` automatically saves the session it creates
as the selected session, so later `task send`/`task view` target it.

## Send a message / start a session

```bash
ort task new "Summarise the risk areas in this repo" --server http://127.0.0.1:3000
```

Prints the acceptance result (session id, message id, status, model, and queue
position/depth if queued) and remembers the session. Follow-ups:

```bash
ort task send "Now list the top three and justify them"
ort task send --session ses_abc123 --server http://127.0.0.1:3000 "..."
```

Follow a run until idle, then print the transcript:

```bash
ort task new  "..." --stream
ort task send "..." --stream
```

Attach files with `-f/--file` (directories only when the server is loopback).
Stdin works too:

```bash
echo "Review the last commit" | ort task send --stream
```

## Check chat outputs (no TUI)

```bash
ort task view                      # readable transcript of the selected session
ort task view --session ses_abc123
ort task view --json               # full messages: parts, tool calls, tokens, errors
```

```bash
ort task status --server http://127.0.0.1:3000   # all root sessions: status, queue, title
ort task status --json
```

Local session DB (sessions persisted by the server/TUI — not by a bare `run`):

```bash
ort session list
ort session list --format json
ort session show ses_abc123
ort session find "headless guide"
ort session inspect ses_abc123 --full
```

DB path: `~/Library/Application Support/opencode-ort/opencode.db` on macOS or
`~/.local/share/opencode-ort/opencode.db` on Linux (`ort db path`). The path is
hardcoded per platform; `OPENCODE_DATA_DIR` is ignored.

### Raw HTTP equivalents

The `task` commands are thin wrappers over the server API, so scripts can call it
directly:

```bash
curl -s http://127.0.0.1:3000/session/status
curl -s "http://127.0.0.1:3000/session?roots=true&limit=100"
curl -s http://127.0.0.1:3000/session/ses_abc123/message
curl -s "http://127.0.0.1:3000/session/ses_abc123/messages?limit=80"
curl -s "http://127.0.0.1:3000/session/ses_abc123/messages?limit=80&before=<cursor>"
curl -s "http://127.0.0.1:3000/session/ses_abc123/messages?limit=80&around=<message_id>"
curl -s http://127.0.0.1:3000/session/ses_abc123/timeline
curl -s -X POST http://127.0.0.1:3000/session/ses_abc123/prompt \
  -H 'content-type: application/json' -d '{"message":"continue please"}'
```

For long sessions prefer `GET /session/{id}/messages` (bounded page; `limit`
defaults to 80/clamped to 500, optional `before`/`after` cursors, or `around`
for a timeline jump). `GET /session/{id}/message` remains the legacy full-list
contract. `/session/{id}/timeline` returns lightweight user-prompt entries for
timeline navigation.

`/session/{id}/prompt` returns `{status:"started"|"queued", message_id, model,
position?, depth?}`. Poll `/session/status` until the session's `idle` is `true`,
then read `/session/{id}/message` (or a page via `/messages`). Live updates are on the SSE stream at
`GET /event` (the same events the TUI consumes). Abort with
`POST /session/{id}/abort` or `POST /session/{id}/prompt/abort`.

## Drive a detached server

1. In the TUI run `/detach` — the server stays up and a reattach command plus URL
   are printed.
2. Point the CLI at it: `ort task target select --server http://127.0.0.1:PORT`
   then `ort task status`.
3. Re-enter later: `ort attach http://127.0.0.1:PORT --session ses_abc123`.

One-shot against a running server (streams the reply; uses a real, resumable
server session, so it appears in `session list`):

```bash
ort run --attach http://127.0.0.1:3000 "explain the last change"
ort run --attach http://127.0.0.1:3000 -c "what did we just do?"
ort run --attach http://127.0.0.1:3000 -s ses_abc123 "keep going"
ort run --attach http://127.0.0.1:3000 -s ses_abc123 --fork "try another approach"
```

With no `-c`/`-s`, `run --attach` creates a fresh server session, waits until it
is idle, and prints the replies after the accepted message.

## Scripting notes

- `ort run --format json` streams assistant text, then prints a final
  `{"type":"completed",...}` line — not a pure JSON stream. Parse the last line,
  or use `task view --json` / the HTTP API for structured data.
- Turns in one session are serialized by the server; concurrent sends queue FIFO
  (`position`/`depth` reported by `task new`/`task send` and shown by `task status`).
- A bare `run` exits with `Error: No API keys configured.` when no provider
  credential is present, listing the accepted env vars.
- `task` commands fail fast: `Task target <url> is unavailable: ...` or
  `No task target selected. Run '...task target select --server <url>' or pass --server.`

## Troubleshooting

- **`No task target selected`** — `task target select --server <url>` or pass
  `--server`.
- **`No task session selected`** on `send`/`view` — `task new`,
  `task target select --session <id>`, or `--session`.
- **Server `unavailable`** — not running, wrong port, or a detached TUI server on
  a non-3000 port. Check the printed URL and `curl <url>/health`.
- **`session list` missing a `run`** — expected; a bare `run` does not use the
  server DB. Use `run --attach` or `task`.
- **Port in use** — `serve --port 3001`, or read the TUI's chosen URL.

## Quick reference

```bash
# server
ort serve --port 3000 --hostname 127.0.0.1
ort web --port 3000
ort attach http://127.0.0.1:3000 --session ses_abc123

# target
ort task target select --server http://127.0.0.1:3000
ort task target show | list | clear

# send
ort task new  "prompt" [--stream] [-f file]
ort task send "prompt" [--stream] [--session ses_abc123]

# read
ort task view   [--session ses_abc123] [--json]
ort task status [--session ses_abc123] [--json]
ort session list | show <id> | find <name> | inspect <id> --full

# one-shot
ort run "prompt"                          # in-process, not persisted
ort run --attach http://127.0.0.1:3000 "prompt"
ort run --attach http://127.0.0.1:3000 -c "prompt"
```

## Evidence

- CLI dispatch and `run` behavior: `crates/opencode-cli/src/main.rs`
  (`run_non_interactive`, `run_chat_session`, `handle_task_*`).
- Task target selection and prompt/view/status client: `crates/opencode-cli/src/main.rs`
  (`selected_task_target`, `handle_task_new`, `handle_task_send`, `handle_task_view`,
  `handle_task_status`).
- Server routes: `crates/opencode-server/src/routes.rs` (`session_prompt`,
  `session_status`, `list_messages`, `event_stream`).
- Server lifecycle and `/detach` watchdog: `crates/opencode-cli/src/server_lifecycle.rs`.
