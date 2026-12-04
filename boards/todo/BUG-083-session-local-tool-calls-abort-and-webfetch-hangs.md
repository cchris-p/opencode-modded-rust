---
id: "BUG-083"
title: "Session-local tool calls abort before completion and webfetch hangs indefinitely"
priority: "P1"
type: "bug"
area: "BUG"
spec: ""
status: "todo"
created: "2026-12-04"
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
