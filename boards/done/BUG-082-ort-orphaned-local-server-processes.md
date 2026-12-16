---
id: "BUG-082"
title: "ORT leaves orphaned local server processes behind after a session ends"
priority: "P2"
type: "bug"
area: "BUG"
spec: ""
status: "done"
created: "2026-12-04"
updated: "2026-12-13"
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

## Dev Notes (2026-12-07)

PR: https://github.com/cchris-p/opencode-modded-rust/pull/232

Root cause confirmed: `close-current-session.sh` signals only the TUI PID (default SIGTERM),
which bypasses `LocalTuiServer::Drop`, so the `serve` child is reparented to init and survives.
A SIGKILL/crash of the TUI has the same effect.

Implemented in `crates/opencode-cli/src/server_lifecycle.rs` plus wiring in `main.rs`:

1. **Parent-liveness watchdog.** `spawn_detached_tui_server` now passes
   `OPENCODE_TUI_PARENT_PID=<tui pid>` to the child. `serve` starts a watchdog thread that
   checks `getppid()` every 2s and terminates itself (`SIGTERM`) once it is reparented, so a
   signal-killed or crashed TUI can no longer leave a server behind. Direct `serve`/`web`/`acp`
   launches never set the env var and are unaffected.
2. **Detach handoff.** `/detach` sends `SIGUSR1`; the child clears a `DETACH_REQUESTED` flag so
   the watchdog stops following the parent. Explicitly detached servers still outlive the TUI.
   The normal `Drop` kill still handles clean exits and panics.
3. **Startup sweep.** `prepare_local_tui_server` calls `reap_orphaned_servers` before choosing a
   port. It walks `/proc`, matches `serve` processes of `opencode-modded-rust`/`scopemux-code`
   (any install path/revision) whose `cwd` is this workspace and whose owner is gone
   (`PPID <= 1` or dead), and terminates them. The `attach` path skips the sweep.
4. **`debug servers [--clean]`** lists product server processes with `pid/ppid/orphaned/cwd` and
   optionally reaps orphans for the current workspace.

The sweep is Linux-only (`/proc`); the in-process watchdog prevents new orphans on other
platforms. Detach is preserved, so the only case a fresh-TUI startup sweep also reaps is a
stale detached server in the same workspace when the user starts a brand-new TUI instead of
reattaching.

Verification performed in a worktree build (`--no-default-features`, `SCOPEMUX_SKIP_NATIVE_BUILD=1`):

- `cargo check -p opencode-cli`, `cargo test -p opencode-cli server_lifecycle::tests` (11 pass),
  `cargo fmt --all --check`, and `cargo clippy -p opencode-cli` (no new warnings) are clean.
- Live watchdog test: launched `serve` with `OPENCODE_TUI_PARENT_PID` under a short-lived shell;
  after the shell exited the process was reparented to PID 1 and reaped by the watchdog within
  ~6s.
- Live detach test: after `SIGUSR1` then killing the parent shell, the server survived as
  intended.
- Sweep test: a no-env `serve` orphan (`ppid=1`) in a temp workspace was reaped by
  `debug servers --clean`; read-only listing in the real checkout now flags the pre-existing
  3187 orphan as `orphaned=true` while leaving the live-parent 3189 server and `ollama serve`
  alone.

### Merge (2026-12-09)

Merged to `development` (merge commit `88a741b`) after CI green (fmt, check, clippy, test,
native). Card moved to `qa`; owner to verify on `development`.

## QA / Closeout — 2026-12-13 (owner, fleet-wide)

- Owner confirms the orphaned-`serve` symptom is no longer observed fleet-wide.
- Current host check (`OIZG-REM-034`, macOS, installed `0.1.19`): 5 live TUIs and
  5 `serve` processes in a strict 1:1 relationship; every `serve` PPID is its live
  TUI, none reparented to PID 1.
- Earlier QA evidence stands (watchdog exits within ~6 s, explicit detach is
  preserved, the startup sweep reaps a PPID-1 orphan and leaves live-parent
  servers alone).
- Disposition: **Fixed** per explicit owner direction; refile if orphans recur.