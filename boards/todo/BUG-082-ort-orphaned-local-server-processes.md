---
id: "BUG-082"
title: "ORT leaves orphaned local server processes behind after a session ends"
priority: "P2"
type: "bug"
area: "BUG"
spec: ""
status: "todo"
created: "2026-12-04"
---

# ORT leaves orphaned local server processes behind after a session ends

## Intake

- Source: owner report (2026-12-04): "this is the only ort session I'm interacting with
  currently, I have no idea why those other processes are still alive."
- Severity: `P2` (resource leak and port/window confusion; no data loss, but stale servers
  accumulate and can serve misleading state).
- Product: `opencode-modded-rust` (TUI-spawned local server lifecycle).

## Evidence (observed 2026-12-04 ~09:41 UTC)

`pgrep -af 'opencode-modded-rust (tui|serve)'` showed five processes:

| PID | Age | Command |
|-----|-----|---------|
| 657958 | 1d 07:00 | `serve --port 3188` (rev `4292f41`, v0.1.5) |
| 1195681 | 03:21 | `serve --port 3187` (rev `88e0502`, v0.1.6) |
| 1280934 | 03:05 | `serve --port 3190` (rev `88e0502`) |
| 1776064 | 00:49 | `tui --port 3189` (the only live TUI) |
| 1776383 | 00:48 | `serve --port 3189` (child of the live TUI) |

Three `serve` processes (3187, 3188, 3190) have no corresponding live TUI; one is over a day
old.

## Root Cause (hypothesis; needs confirmation)

- The TUI spawns a local `serve` per launch. That child is not reliably reaped when the TUI
  exits, is closed, or crashes/is killed, so `serve` survives as an orphan.
- There is no startup reconciliation that detects and terminates an orphaned `serve` for a
  workspace/port range before spawning a new one.
- Not the old `close-current-session.sh` matcher bug: the matcher now recognizes
  `opencode-modded-rust` (`scripts/close-current-session.sh:152`). This is process lifetime /
  reaping.

## Reproduction

1. Launch `ort` (spawns a local `serve` on a fresh port).
2. End the session / quit the TUI, or kill the TUI process.
3. Observe `pgrep -af 'opencode-modded-rust serve'` still lists the child `serve`.

## Expected

- A TUI-spawned `serve` terminates when its TUI ends (normal quit, `close-current-session`,
  or crash/panic).
- `ort` startup reaps or refuses to leave orphaned `serve` processes for the workspace.
- No `serve` outlives the TUI that owns it.

## Fix Plan

1. Tie the spawned server lifetime to the TUI: parent-death signal, process-group kill, or
   explicit shutdown on every TUI exit path (including panic).
2. Add a startup sweep: detect stale `serve` processes for this workspace with no live
   parent TUI and terminate them (bounded to `opencode-modded-rust` binaries only).
3. Optional: `opencode-modded-rust debug servers` / `ort doctor` to list and clean orphans.
4. Regression test: spawning a TUI server and ending the TUI leaves no `serve`.

## Done When

- Ending a session leaves no orphaned `serve`.
- A startup sweep cleans pre-existing orphans for the workspace.
- Manual verification shows exactly one `serve` per live TUI.

## Notes

- Filed 2026-12-04. Manual cleanup of the three existing orphans is separate from the code
  fix; never kill the live TUI's server on port 3189.
