---
id: "BUG-103"
title: "A single ORT session can reach ~30 GB RSS and trigger a host-wide OOM (no per-session bound)"
priority: "P1"
type: "bug"
area: "BUG"
spec: "invariants/runtime-lifecycle.md"
status: "done"
created: "2026-12-12"
updated: "2026-12-17"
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
## Measurement (Step 0, 2026-12-12, mb1)

Timeboxed attribution against the live mb1 host:

- Kernel OOM (journal, 2026-12-11 11:39:10): `Out of memory: Killed process 798307
  (opencode-modded) total-vm:35100568kB, anon-rss:30262156kB`, `constraint=CONSTRAINT_NONE`,
  `global_oom`, invoked by `redis-server`. Confirms one server process reached ~30 GB
  anon RSS and the OOM was global.
- Live sessions (2026-12-12 21:09-21:11): three servers at VmRSS 1.53 GB, 0.43 GB, and
  0.32 GB, each with 6 `plugin-host.ts` children (~40-48 MB each). A 75 s idle sample of
  the largest (pid 2185712) held `VmRSS 1,531,852 kB` / smaps_rollup `Rss 1,533,076 kB`
  flat (no growth while idle), `Anonymous 1,503,184 kB`.
- 8 orphaned `plugin-host.ts` children at PPID 1 totalling ~260 MB RSS were also present
  (BUG-102; its fix is not yet deployed on mb1).

Finding: the ~30 GB was the **server process's own anon RSS**, not plugin children
(children are separate processes, ~260 MB for eight). No growth reproduced in the short
idle window, so no standalone leak was proven in the timebox. The 30 GB case is
consistent with active-session accumulation (context/tool output/provider buffers)
growing the server heap; the bound is defense-in-depth and the host-OOM containment fix.
No separate leak card filed: a leak is not proven, and abort-on-limit is the required
safety property.

## Fix Implemented (2026-12-12)

- **Env:** `OPENCODE_SESSION_MEMORY_MAX_MB` (0/unset disabled), parsed once in
  `opencode_plugin::memory` and shared by the CLI and plugin crates.
- **Linux primary:** when set and a user manager is reachable, the server is spawned as a
  transient `systemd-run --user --scope --unit=ort-session-<port>.scope
  -p MemoryMax=<N>M -p MemorySwapMax=0 -- <exe> serve ...`, bounding the whole tree
  (server + plugin children). `LocalTuiServer` tracks the unit; `stop()`/`Drop` run
  `systemctl --user stop <unit>` (not just kill `systemd-run`'s pid). `/detach` leaves the
  scope running and skips the SIGUSR1 parent-liveness handshake, because under a scope the
  server's PPID is `systemd-run`, not the TUI.
- **Fallback / macOS:** direct spawn applies `RLIMIT_AS` via `pre_exec` in
  `spawn_detached_tui_server`; `PluginSubprocess::spawn` applies the same per-process
  `RLIMIT_AS` to every plugin child (documented as per-process, not aggregate).
- **Resume:** unchanged — a killed/limited server surfaces `TuiExit::ServerLost`, which
  already prints `ort --session <id>` (FEAT-090). No second resume path added.
- **Default:** ORT leaves it at 0; the standards `ort()` launcher supplies the per-host
  value from `opencode/host-limits.json` (cross-link only; launcher change is out of scope).

## Verification (Gate 2)

- `cargo fmt --all --check` — pass.
- `cargo clippy -p opencode-cli -p opencode-tui --all-targets` — pass (hard errors; repo
  has not adopted `-D warnings`).
- `cargo test -p opencode-plugin --lib` — 5 passed (incl. limit parsing).
- `cargo test -p opencode-cli` — 50 passed with `--test-threads=1` (incl. scope argv,
  unit-name, and parse tests). The only parallel failure remains the pre-existing
  ephemeral-port test.
- Not run in this environment: the interactive mb1 run with
  `OPENCODE_SESSION_MEMORY_MAX_MB=2048` (co-located services survive + resume hint
  prints). Pending QA on the merged `development` Linux build.

## PR / Merge

- PR: https://github.com/cchris-p/opencode-modded-rust/pull/266- Merge commit: `030e63f` (PR #266, merged into `development`).

## QA (ort-self-qa, 2026-12-12)

- Profile: `.opencode/skills/ort-self-qa` + `invariants/qa/README.md`.
- Integrated: `scripts/qa/ort-qa.sh interrupt` and `tui-interrupt` PASSED at default
  (unset) env, confirming vanilla parity — no scope and no RLIMIT when unset.
- Not run: the interactive mb1 run with `OPENCODE_SESSION_MEMORY_MAX_MB=2048`
  (transient user scope with `MemorySwapMax=0`, co-located services survive, TUI
  prints the resume hint). This is Linux-primary behavior and must run on mb1 against
  the merged `development` build. Card stays in `qa`.

## Deployed QA — v0.1.18 (rev `6bf91ad`), mb1

The deployed Linux binary (`0.1.18`, rev `6bf91ad`) carries the scope code
(`ort-session-`, `OPENCODE_SESSION_MEMORY_MAX_MB`). On mb1
(`systemctl --user is-system-running` = `running`, `XDG_RUNTIME_DIR=/run/user/1000`):

- Ran the exact mechanism the code uses:
  `systemd-run --user --scope --unit=ort-session-46911.scope -p MemoryMax=2048M
  -p MemorySwapMax=0 -- <bin> serve ...`.
- `systemctl --user show` reported `MemoryMax=2147483648`, `MemorySwapMax=0`,
  `MemoryCurrent=195198976`, `LoadState=loaded`; the server ran with 6 plugin
  children inside the scope.
- `systemctl --user stop ort-session-46911.scope` killed the tree
  (`serve_alive_after_stop=0`, unit `inactive`); co-located `redis-server` stayed up.

Remaining live gate: the interactive TUI run with `OPENCODE_SESSION_MEMORY_MAX_MB=2048`
confirming the resume hint prints on a bound breach. The scope/teardown mechanism is
verified and the resume surface is the unchanged FEAT-090 path. Shipped in v0.1.18;
eligible under the 90-day shipped-unverified auto-close policy if no defect surfaces.
Card left in `qa`.

## Work note — 2026-12-16 (mb1: bound not wired; second host OOM)

- While investigating a stuck mb1 cap ("ghost" session) on the installed stable
  binary `0.1.19` (main `355c2d6`), a suspended (`T` state) ORT backend
  (pid 1675361) was observed holding **10.5 GB RSS** (`Rss` 10,379,580 kB, ~192 MB
  swap) for ~7.6 h before it was reaped.
- A **second global OOM** hit mb1 after the bound code shipped:
  `2026-12-15 09:05:43 Out of memory: Killed process 1689962 (opencode-modded)
  total-vm:23999892kB, anon-rss:20267048kB` (~20.3 GB). The original 2026-12-11
  OOM was ~30.3 GB (pid 798307).
- The per-session bound is not active on mb1: `~/standards/opencode-config`
  never exports `OPENCODE_SESSION_MEMORY_MAX_MB`, `opencode/host-limits.json`
  has no memory key, and serve processes run directly under their TUI with no
  `ort-session-<port>.scope` (`/proc/<pid>/cgroup` had no `ort-session-` scope;
  `systemctl --user list-units 'ort-session*'` empty).
- This is the launcher wiring deferred to standards, now tracked as standards
  `OPS-007` (filed 2026-12-16, P1).
- Suspended-session cap deadlock and reaping are handled in standards commit
  `0b5830c` (`opencode-reap-suspended-ort`).
- Card remains in `qa`: the live bound verification gate is still open and now
  depends on `OPS-007` wiring the bound on mb1.


## Work note — 2026-12-16 (owner symptom report; permanent working-set follow-up)

- Owner reports long sessions progressively slow down while scrolling up through
  large history, token output slows, the session feels likely to crash, and
  other sessions on the machine may be affected. Some of this may be host memory
  pressure; attribution is not yet measured on the current build.
- A permanent working-set follow-up is now filed as `FEAT-101`
  (`Paginate long-session transcript loading with bounded server and TUI history
  memory`): server/storage lazy+paged message loading, bounded TUI page cache
  with loading state, and page/timeline jumps that do not require full-history
  residence.
- `BUG-103` remains the **hard per-session memory cap and host-OOM containment**
  card (the bound is still not wired on mb1 pending standards `OPS-007`). It is
  not the full fix for long-session history memory growth; `FEAT-101` owns that
  working-set reduction.
- Related symptom dimensions routed by owner report (2026-12-16):
  - long-history scroll/render regression or residual O(total messages) per-frame
    scan → `BUG-049` follow-up note and `FEAT-101`;
  - token-output slowdown → measure context/compaction vs memory pressure before
    filing separately;
  - disk/WAL growth → already addressed by `BUG-093` (`done`).

### Telemetry signal added — 2026-12-16

- Fleet perf archive (`STD-199`, 706 samples through 2026-12-16) shows high
  accumulated per-turn TUI work on long sessions/turns: `tui_draw_ms` p95
  217.2 s / max 1,320.0 s, `tui_sync_ms` p95 3.15 s / max 16.96 s,
  `tui_starvation_ms` p95 82.7 s. These are turn-window sums, not RSS, so they
  do not prove the memory cause; they support the long-session working-set
  investigation in `FEAT-101`.
- Current telemetry has no server RSS or message/history-size fields; the
  schema/capture extension is tracked as `FEAT-102`
  (`Extend performance telemetry with long-session history, memory, and paging
  dimensions`), which `FEAT-101` consumes for baseline/attribution.

### FEAT-101 baseline/after memory evidence — 2026-12-16

- Same isolated DB fixture (129 sessions, 11,972 messages, 34.1 MB estimated
  history; plus one synthetic 2,000-message session) on current development:
  - before FEAT-101: server startup `server_rss_mb=302`,
    `loaded_message_count=11,972`, `loaded_history_bytes=34,136,562`;
  - after FEAT-101 lazy startup/paging: `server_rss_mb=87` (earlier run 109),
    `loaded_message_count=0`, `loaded_history_bytes=0`, with paged reads only
    touching one 80-message/366 KB page at a time.
- This removes the idle/startup history working-set growth; the hard per-session
  cap and host-OOM containment remain on `BUG-103` (standards `OPS-007` wiring).

### OPS-007 wiring landed — 2026-12-16

- Standards commit `219a726` (`OPS-007`) adds optional `session_memory_max_mb` to
  `opencode/host-limits.json`, declares `8192` MB for `matrillobase1`, and wires
  `opencode-config` to export/clear `OPENCODE_SESSION_MEMORY_MAX_MB` and
  `opencode-host-limits` to display it. Local shell verification passed.
- Remaining gate is live mb1 scope/breach verification after fleet standards sync;
  product-side lazy startup/paging evidence is separate and recorded above.

### Live bound-breach QA — 2026-12-17 (mb1)

- **Build / wiring:** stable `opencode-modded-rust 0.1.21` (rev `cd98299`) on
  `matrillobase1`; standards checkout `3dd044c` includes `OPS-007` (`219a726`);
  `opencode/host-limits.json` declares `matrillobase1.session_memory_max_mb=8192`;
  a fresh `bash -lc 'source ~/standards/opencode-config'` exports
  `OPENCODE_SESSION_MEMORY_MAX_MB=8192`, and `opencode-host-limits` prints
  `matrillobase1: sessions=3/4 memory_max=8192MB ...`.
- **Dedicated test launch:** TUI launched in tmux from `/home/matrillo/ort-mem-qa`
  with `XDG_RUNTIME_DIR=/run/user/1000` and
  `DBUS_SESSION_BUS_ADDRESS=unix:path=/run/user/1000/bus`; `ort` selected port
  `3189`. Pre-existing sessions on ports `3187`/`3188` were not touched.
- **Scope pre-check:** `systemctl --user show ort-session-3189.scope` reported
  `MemoryMax=8589934592`, `MemorySwapMax=0`, `LoadState=loaded`,
  `ControlGroup=/user.slice/user-1000.slice/user@1000.service/app.slice/ort-session-3189.scope`;
  server pid `3946710` and its 6 `plugin-host.ts` children all resolved to that
  cgroup; baseline `MemoryCurrent=170844160`.
- **Session:** `ses_ae2dfe8ac078427caa3005bfdaa3916b` created and completed one
  turn in the TUI (2 messages persisted before the breach).
- **Breach:** created a 9 GiB sparse file in the session workspace and requested
  it through the server's file-content path (server-process allocation inside the
  scope):
  - `truncate -s 9G ~/ort-mem-qa/breach.bin`
  - `curl -sS --max-time 90 "http://127.0.0.1:3189/file/content?path=breach.bin"`
    -> `curl: (52) Empty reply from server` after ~13 s.
- **Kernel / cgroup evidence** (`journalctl -k --since "2026-12-17 07:03:45" -o
  short-iso`, 07:04:06 UTC):
  - `oom-kill:constraint=CONSTRAINT_MEMCG,nodemask=(null),cpuset=user.slice,mems_allowed=0,oom_memcg=/user.slice/user-1000.slice/user@1000.service/app.slice/ort-session-3189.scope,task_memcg=/user.slice/user-1000.slice/user@1000.service/app.slice/ort-session-3189.scope,task=opencode-modded,pid=3946710,uid=1000`
  - `Memory cgroup out of memory: Killed process 3946710 (opencode-modded) total-vm:11413904kB, anon-rss:8279992kB, file-rss:25940kB, shmem-rss:0kB, UID:1000 pgtables:16560kB oom_score_adj:0`
  - No `CONSTRAINT_NONE` / global-OOM line; only the scope's OOM lines for the day.
- **Containment / services survived:** `redis-server` pid `5433` remained up;
  untouched ORT servers `2446791` (3187) and `3721398` (3188) remained up; host
  `free -m` after breach showed 32089 MiB total / 28834 MiB available; the scope
  unit exited (`LoadState=not-found`).
- **Resume path:** TUI survived (outside scope) and printed:
  `The local ORT server stopped unexpectedly.`
  `Your session is stored on disk; reopen it with:`
  `Resume this session:`
  `  ort --session ses_ae2dfe8ac078427caa3005bfdaa3916b`
  `session inspect ses_ae2dfe8ac078427caa3005bfdaa3916b` confirmed the session
  remained active with 2 persisted messages (user "Reply with the single word
  ok.", assistant "ok") after the server died.
- **Plugin hosts:** no `plugin-host.ts` from the killed server remained; only the
  6+6 children of the untouched 3187/3188 servers survived.
- **Cleanup:** removed `breach.bin` and the test tmux session; no `serve --port
  3189` process remains.
