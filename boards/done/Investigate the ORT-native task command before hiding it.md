---
id: "CLI-020"
title: "Investigate the ORT-native task command before hiding it"
priority: "P3"
type: "investigation"
area: "CLI"
spec: "wiki/cli-surface.md"
status: "done"
created: "2026-12-25"
---

# Investigate the ORT-native task command before hiding it

## Summary

Resolve whether the ORT-native `task` command is the Cline-style headless workflow the owner wants, and therefore whether it should be excluded from `CLI-019`'s hide operation.

## Why this exists

`CLI-019` hides unused preexisting subcommands from top-level help. `serve`, `web`, `acp`, and `github` predate the fork, but `task` does not: it is ORT-native. It also appears to implement the owner's wished-for Cline-style headless workflow (prompt/check conversations without keeping the TUI open). Hiding it without confirming that would risk hiding a wanted capability.

## What is already known

- `task` is ORT-native: added by `c11addbb` (2026-09-16, "feat(cli): add task target selection"); absent from the upstream/vanilla CLI history.
- It was delivered as the Cline-style CLI task surface: `CLI-001` (task send), `CLI-006` (status), `CLI-007` (target selection), `CLI-012` (file attachments); documented in `wiki/cli-surface.md` ("Intended Headless (Cline-like) Workflow") and `invariants/cli-task-targeting.md`.
- It drives a running server's canonical session runtime over HTTP (`/session`, `/session/{id}/prompt`, `/session/{id}/message`, `/session/status`), not the interim `run` AgentExecutor path.
- It requires an explicit target server; it does not itself start or keep a server alive. `serve` or `ort` + `/detach` provides the server.

## Questions to resolve

- Is `task` actually the headless capability the owner wants, or is a different surface (e.g. `attach`, `run --attach`, or a future detached workflow) a better match?
- Does the owner want `task` visible in `--help`, hidden but retained, or removed?
- If retained visible, which docs should present it as the supported headless path?
- If hidden, should it be hidden alongside the four inherited commands or left visible as the one wanted exception?

## Done when

- A decision is recorded here: keep visible, hide, or remove.
- `CLI-019` is updated to match (scope and docs stance).
- Any follow-up card needed for a different headless surface is created.

## Decision (2026-12-25)

- Keep `task` visible. The owner confirmed it is the wanted Cline-style headless workflow (prompt/check conversations without keeping the TUI open).
- `CLI-019` was updated to hide only `serve`, `web`, `acp`, and `github`.
- No follow-up headless-surface card is needed.

## Related Items

- `CLI-019` Hide unused preexisting CLI subcommands from top-level help
- `CLI-001` Copy Cline-style CLI task send conventions (done)
- `CLI-006` Task status surface (done)
- `CLI-007` Task target selection (done)
- `CLI-012` CLI task file attachments (done)

## Notes

- Owner statement: the wanted capability is Cline's headless mode — "check/prompt my conversations without keeping the TUI open."
- Evidence locations: `crates/opencode-cli/src/main.rs:142-145,325-390,950-952,3475-4210`; `wiki/cli-surface.md:82-135`; `invariants/cli-task-targeting.md`.