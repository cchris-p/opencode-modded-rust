---
id: "BUG-102"
title: "Orphaned plugin-host bun subprocesses outlive their server and keep burning CPU"
priority: "P2"
type: "bug"
area: "BUG"
spec: "invariants/runtime-lifecycle.md"
status: "todo"
created: "2026-12-12"
updated: "2026-12-12"
---

# Orphaned `plugin-host` subprocesses outlive their server and keep burning CPU

## Intake

- Source: owner report routed via host-capacity analysis (2026-12-12), measured on
  `matrillobase1` (mb1).
- Severity: P2 (resource leak; manual kill is a workaround; escalates toward P1
  while it competes for cores on the shared ORT host).
- Product: `opencode-modded-rust` (plugin subprocess lifecycle).
- ORT-scope only. The host VM migration and host-limits tuning from the same
  report are out of scope for this card.

## Summary

Two `bun ... plugin-host.ts` processes with PPID 1 were observed on mb1 burning
~120% and ~121% CPU for 20+ hours. They are leftovers from ended ORT sessions:
the server that spawned them is gone, so the plugin-host children outlive their
owner and are never reaped.

This is distinct from:

- `BUG-082` / `BUG-092`, which cover orphaned `opencode-modded-rust serve`
  processes (the server, not its plugin-host children).
- `BUG-083`, which bounded a *live* plugin-host that stopped responding (hook
  timeout). That fix keeps a turn from parking; it does not terminate the child.

## Reproduction (reported; needs re-confirmation on this checkout)

On the affected host:

```sh
pgrep -af 'plugin-host.ts'          # two bun processes, PPID 1
ps -o pid,ppid,%cpu,etime,command -p <pid>
```

Expected: no plugin-host child outlives the server/session that spawned it.

## Impact

- Wasted CPU on the shared host that carries the ORT session workload; compounds
  the 3-soft/4-ceiling session cap (`~/standards/opencode/host-limits.json`).
- Silent accumulation across crashes/kills: each leaked child consumes memory and
  a core indefinitely.
- Makes "is the box out of capacity?" diagnosis harder, because the load comes
  from sessions that no longer exist.

## Evidence

- Reported measurement (mb1, 2026-12-12): two `bun ... plugin-host.ts` at PPID 1,
  ~120%/121% CPU, 20h+.
- `BUG-083` notes one plugin-host pegged near 100% CPU while a live turn was
  wedged.
- `boards/done/session-run-can-end-without-terminal-state.md` already records
  "two long-lived plugin-host bun processes" surviving a stuck session.
- Not yet reproduced from this checkout; first step is to confirm live and capture
  the parent/child relationship before killing anything.

## Root Cause (confirmed in source, 2026-12-12)

- `PluginSubprocess::spawn` sets `.kill_on_drop(true)`
  (`crates/opencode-plugin/src/subprocess/client.rs:158-168`), but `kill_on_drop`
  only fires when the `Child` is dropped. It does not run when the owning server
  is `SIGKILL`ed (for example by the OOM killer in `BUG-103`) or exits via
  `std::process::exit`.
- `PluginLoader::shutdown_all` exists
  (`crates/opencode-plugin/src/subprocess/loader.rs:188`) but has **no call
  sites** anywhere in the workspace (`grep -rn shutdown_all crates/`). So even a
  clean server shutdown never asks plugin hosts to exit.
- The parent-liveness watchdog ends the server with `terminate_self` ->
  `libc::raise(SIGTERM)` + `std::process::exit(0)`
  (`crates/opencode-cli/src/server_lifecycle.rs:421-428`); neither path runs
  destructors, so plugin children are left behind.
- The startup reaper only enumerates `serve` invocations
  (`crates/opencode-cli/src/server_lifecycle.rs:171`,
  `collect_serve_processes`); it never looks for `plugin-host.ts`, and the macOS
  path reaps `serve` only (see `BUG-092`).

## Fix Plan

1. Bind the plugin-host child to its owner: parent-death signal (Linux
   `PR_SET_PDEATHSIG`), process group, or explicit kill on all server exit paths
   (normal, panic, abort, `SIGTERM`).
2. Extend the startup sweep to detect `bun ... plugin-host.ts` children with no
   live owning server and terminate them (cross-platform, bounded to known
   binaries/paths).
3. Ensure a plugin host with no owning session cannot sit idle-but-alive.
4. Regression test: start a session, end/kill the server, assert no
   `plugin-host.ts` child survives.
5. Optional: `ort doctor` / `debug processes` to list and clean leaked children.

## Done When

- Ending or killing a session leaves no plugin-host child.
- Startup reaps pre-existing orphans on Linux and macOS.
- A manual `pgrep` after a normal quit and after a hard kill shows zero leftovers.

## Links

- `BUG-082` orphaned local `serve` processes
- `BUG-092` macOS orphan reap gap (Linux-only sweep)
- `BUG-083` plugin-host hook timeout on a live turn
- `done/session-run-can-end-without-terminal-state`

## Disposition

Open — filed from host-capacity analysis 2026-12-12.
