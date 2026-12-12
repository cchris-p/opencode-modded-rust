---
id: "BUG-103"
title: "A single ORT session can reach ~30 GB RSS and trigger a host-wide OOM (no per-session bound)"
priority: "P1"
type: "bug"
area: "BUG"
spec: "invariants/runtime-lifecycle.md"
status: "todo"
created: "2026-12-12"
updated: "2026-12-12"
---

# One ORT session can consume ~30 GB and OOM the whole host

## Intake

- Source: owner report routed via host-capacity analysis (2026-12-12); kernel OOM
  log from mb1 dated 2026-12-11.
- Severity: P1 — a single session can destabilize the entire host (the OOM killer
  ran globally and killed co-located services). Workaround is the 3-soft/4-ceiling
  session cap; there is no per-session memory bound.
- Product: `opencode-modded-rust` (local server / session runtime memory).
- ORT-scope only. The r730-1→r730-2 VM migration and host-limits tuning from the
  same report are out of scope for this card.

## Summary

On mb1, one `opencode-modded` process at `total-vm:35100568kB` /
`anon-rss:30262156kB` triggered a **global** OOM (`CONSTRAINT_NONE`), and
`redis-server` invoked the oom-killer. A single runaway session therefore crashes
the box instead of being contained to itself. The systemd scope carries
`MemoryMax=infinity` / `MemoryHigh=infinity`, so nothing bounds one session.

This is a different gap from `FEAT-090` (memory pressure warnings + graceful
crash resume). Warnings surface pressure; they do not cap one session and cannot
prevent a global OOM.

## Evidence

- Kernel log (mb1, 2026-12-11):
  `Out of memory: Killed process 798307 (opencode-modded) total-vm:35100568kB, anon-rss:30262156kB`
  and `redis-server invoked oom-killer ... global_oom ... task=opencode-modded`.
- Live context (mb1, 2026-12-12): one session at ~1.5 GB / 113% CPU with 6
  plugin-host children; the 30 GB case is the failure mode to bound.
- No cgroup/rlimit cap was found in the ORT spawn path. The server is spawned by
  `spawn_detached_tui_server` (`crates/opencode-cli/src/main.rs:1364-1420`) with
  only `current_dir`/`env`/stdio set and no `pre_exec` or `RLIMIT_*`; the scope
  shows `MemoryMax=infinity`.
- `FEAT-090` already added an advisory monitor in
  `crates/opencode-tui/src/memory.rs` (available-memory warning/critical +
  server-lost resume). It is a TUI-side warning, not a server-side bound.

## Open question (investigate first)

Is the ~30 GB growth a **leak** or a legitimate working set? A cap alone converts a
host OOM into a session kill, which can hide a leak. Step 1 is to reproduce and
attribute RSS growth over a long session (context retention, accumulated tool
output, plugin-host children, provider buffers) before fixing.

## Fix Plan

1. Reproduce and attribute the ~30 GB RSS with a long-session memory sample; record
   the dominant contributor (leak vs. expected).
2. Add a configurable per-session memory bound at local-server spawn (for example
   `RLIMIT_AS`/`setrlimit` via `pre_exec`, or a systemd scope) with a sane default
   and an env override. The bound must cover the server and its plugin-host
   children, not just the TUI.
3. On hitting the bound, fail the session cleanly and surface the resume path
   (reuse `FEAT-090`'s `TuiExit::ServerLost` / `ort --session <id>`); never a
   silent host OOM.
4. If step 1 finds a leak, fix it — the bound is defense-in-depth, not the fix.
5. Note: the launcher-side `systemd-run --scope -p MemoryMax=...` variant lives in
   `~/standards/opencode-config` (the `ort()` function). If that route is chosen
   instead of an in-product limit, file the launcher change in `standards` and
   cross-link here. This card owns the in-product bound plus the investigation.

## Done When

- A single runaway ORT session is bounded/killed without invoking the global OOM
  killer or killing co-located services.
- The ~30 GB growth is explained: leak fixed, or documented as expected with a
  bound.
- A regression measurement records peak RSS under the bound.

## Links

- `FEAT-090` two-level memory pressure warnings and graceful server-crash resume
- `BUG-102` orphaned plugin-host children also consume per-session memory
- standards `opencode/host-limits.json` (3 soft / 4 ceiling)
- INFRA-003 r730-1 memory overcommit (host-side, out of ORT scope)

## Disposition

Open — filed from host-capacity analysis 2026-12-12.
