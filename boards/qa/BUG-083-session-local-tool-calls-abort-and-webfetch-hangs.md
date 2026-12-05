---
id: "BUG-083"
title: "Session-local tool calls abort before completion and webfetch hangs indefinitely"
priority: "P1"
type: "bug"
area: "BUG"
spec: ""
status: "qa"
created: "2026-12-04"
updated: "2026-12-05"
---

# Session-local tool calls abort before completion and webfetch hangs indefinitely

## Intake

- Source: `continue.txt` report (2026-12-04), converted to this card; the scratch file was
  removed.
- Severity: `P1` (all work in the affected session is blocked).
- Product: `opencode-modded-rust` (tool runner / transport, session-local).

## Symptoms

- Every tool call returns `Run ended before completion: aborted`, including `bash` with
  `echo ok` and a 5s timeout.
- `webfetch` never returns on any URL (hangs indefinitely).
- Concurrent sessions on the same machine run tools normally; ORT is on the latest version.
- Session-local: a fresh session is required to make progress.

## Reproduction

1. Open a session in `/home/matrillo/apps/aa-studies` (model
   `opencode-go/deepseek-v4.1-flash`).
2. Call `bash` with `command: "echo ok"`, timeout 5000.
3. Observe `Run ended before completion: aborted` instead of `ok`.

Expected: the tool returns output; `webfetch` completes or errors within its timeout.

## Impact

Blocks file reads/writes, git, Gitea, board updates, and research in the affected session.
A pending task (TikTok profile triplev.me to a private Gitea repo plus an aa-studies
tracking card) was blocked by this.

## Investigation Notes (from the report)

- Compare the affected session's tool-runner/transport state against a healthy session.
- Check for a wedged subprocess or an unclosed stream in the aborting session.
- Not version skew: confirmed on the latest binary.

## Done When

- A session-local abort state cannot wedge all tools; `webfetch` honors its timeout.
- Root cause identified and a regression test added.

## Investigation - 2026-12-05 (live wedge on v0.1.7)

Two live sessions wedged on the installed `v0.1.7` artifact (`6dc24cb`,
deployed 2026-12-04 22:40), both created after that deploy:

- `ses_a9c5…` (port 3188, created 2026-12-04T23:44:30)
- `ses_0575…` (port 3189, created 2026-12-05T03:15:44)

Observed state:

- `/session/status` reports both sessions `busy:true`, elapsed ~15-19h.
- The last assistant message has `finish:"tool-calls"` (reasoning + one
  `tool_call`, e.g. `bash`/`read`/`webfetch`) and **no `tool_result` part**.
- `/permission` and `/question` are empty, so the turn is not waiting on a user
  decision.
- Every runtime thread is parked on a futex: the run task is on an **unbounded
  async await**, not busy and not crashed.
- Each affected server has one `plugin-host.ts` process pegged near 100% CPU
  (the healthy server on 3187 has none); the exact stuck hook is not introspected
  live, but the only unbounded awaits between finalizing the tool-call message
  and appending a tool result are plugin hooks.

The tool-turn path finalizes the assistant message, then awaits, in order:
`chat.message` plugin hook, `tool.definition`/`tool.execute.before|after` hooks,
and the tool itself (bounded by each tool's timeout). `opencode_plugin::trigger`
had **no timeout**, so a plugin host that stops responding parks the turn before
any tool result is recorded, and the session stays `busy` indefinitely (the
default run watchdog is disabled: `DEFAULT_RUN_TIMEOUT_MS = 0`).

## Fix

- `crates/opencode-plugin/src/lib.rs`: `PluginSystem::trigger` now delegates to
  `trigger_with_timeout` with a hard per-hook bound (`HOOK_TIMEOUT = 15s`).
  Timed-out hooks fail open as `Err(HookError::Timeout)`; the caller logs and the
  turn continues. This bounds `chat.message` and `tool.execute.*`, so a wedged
  plugin host can no longer park a tool-call turn. Covered by
  `hung_hook_times_out_instead_of_parking_the_turn`.
- This is intentionally a product-level liveness guarantee, not a plugin-specific
  patch: any future hook on the tool path inherits the bound.

Remaining proven-hardening candidate (separate follow-up, not required to unblock
this card): the subprocess client holds `rpc_lock` across `write_request` before
its own timeout, so a full pipe can still hold the lock; the new wrapper drops
that future and releases the lock on timeout, which is why the turn recovers.

## Verification

- `cargo test -p opencode-plugin --lib` -> 4 passed (includes the timeout test).
- `cargo test -p opencode-session --lib` -> 192 passed.
- `cargo test -p opencode-server --lib` -> 82 passed (including
  `prompt_path_executes_tool_and_returns_final_text`).
- Live verification pending: build, restart the wedged sessions, issue a tool
  call, and confirm a result is recorded within the hook bound.
