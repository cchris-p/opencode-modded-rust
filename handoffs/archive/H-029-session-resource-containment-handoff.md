---
id: "H-029"
title: "Session resource containment: plugin-host reaping + per-session memory bound - Handoff"
status: "complete"
created: "2026-12-12"
updated: "2026-12-17"
owner: ""
target: "development"
blocked_reason: ""
needs_human: ""
items: ["BUG-102", "BUG-103"]
---

# Session resource containment - Handoff

## Objective

Stop one ORT session from degrading the whole host. Two independent defects, both
filed from a host-capacity analysis on mb1 (2026-12-12):

| Order | Item | Role |
|---|---|---|
| 1 | `BUG-102` | Orphaned `plugin-host` bun children outlive their server and keep burning CPU. |
| 2 | `BUG-103` | A single session can reach ~30 GB RSS and trigger a host-wide OOM; there is no per-session bound. |

Sequential, one PR per item, both branched from `development`. The items are
mostly file-disjoint but both touch `opencode-cli`, so land `BUG-102` first to
keep review and rollback clean. Do not edit code and cards in the same PR unless
the card says so.

## Next agent: start here

1. Read this handoff and both cards in full:
   - `boards/todo/BUG-102-orphaned-plugin-host-subprocesses.md`
   - `boards/todo/BUG-103-unbounded-session-memory-host-oom.md`
2. `git -C ~/apps/opencode-modded-rust branch --show-current` must be
   `development`; the worktree must be clean.
3. Implement `BUG-102` via the repo PR flow (`board-item-to-pr` on `BUG-102`):
   branch from `development`, implement, verify Gate 1, open PR, merge.
4. Re-branch from the freshly merged `development` and implement `BUG-103`
   (Gate 2), then merge.
5. Move each card to `qa` (not `done`) with recorded evidence after its PR
   merges. Run `ort-self-qa` before final completion.

## Out of scope (do NOT implement here)

- `r730-1 -> r730-2` VM migration (INFRA-003): host-side, separate board.
- `opencode/host-limits.json` 3-soft/4-ceiling tuning: `~/standards`.
- Launcher-side `systemd-run` in the `ort()` shell function
  (`~/standards/opencode-config`): if that path is chosen for `BUG-103`, file a
  standards card and cross-link. This repo owns the in-product capability.

---

## Gate 1 — BUG-102: reap plugin-host children

### Confirmed root cause (already in the card)

- `PluginSubprocess::spawn` sets `.kill_on_drop(true)`
  (`crates/opencode-plugin/src/subprocess/client.rs:158-168`); drop does not run
  on `SIGKILL` (OOM) or `std::process::exit`.
- `PluginLoader::shutdown_all` (`crates/opencode-plugin/src/subprocess/loader.rs:188`)
  has **no call sites** (`grep -rn shutdown_all crates/`).
- The parent-liveness watchdog ends the server via
  `terminate_self` -> `libc::raise(SIGTERM)` + `std::process::exit(0)`
  (`crates/opencode-cli/src/server_lifecycle.rs:421-428`), no destructors.
- The startup reaper enumerates `serve` only
  (`server_lifecycle.rs:171`, `collect_serve_processes`); it never matches
  `plugin-host.ts`.
- Plugin host is spawned as `bun run <cache>/opencode/plugin-host.ts`
  (`subprocess/runtime.rs:24-27`, `loader.rs:61-66`).

### Implementation

1. **Call graceful shutdown.** Add
   `pub async fn shutdown_plugins()` next to `set_plugin_loader`/`get_plugin_loader`
   in `crates/opencode-server/src/routes.rs` that calls
   `get_plugin_loader().shutdown_all().await`. Invoke it from the server's normal
   exit path in `crates/opencode-cli/src/main.rs::run_server_command` after the
   serve future returns, and from a `tokio::signal::ctrl_c` / `SIGTERM` handler.
   Keep it idempotent.
2. **Parent-death coupling on Linux.** In
   `PluginSubprocess::spawn` (`subprocess/client.rs`), add
   `#[cfg(target_os = "linux")]` `pre_exec` that sets
   `libc::prctl(libc::PR_SET_PDEATHSIG, libc::SIGKILL)`, and immediately re-check
   the parent PID after spawn to close the fork/prctl race. This kills plugin
   children even when the server is `SIGKILL`ed.
3. **Cross-platform reaper.** Add `reap_orphaned_plugin_hosts()` to
   `crates/opencode-cli/src/server_lifecycle.rs`:
   - Match processes whose args contain `plugin-host.ts` **and** whose script
     path is under `dirs::cache_dir()/opencode/plugin-host.ts` (do not kill
     unrelated bun/node processes).
   - Reuse `is_orphaned` (PPID <= 1 or dead parent).
   - On macOS, match on the script path in `ps -ww -Ao pid=,ppid=,command=`
     output (cwd may be empty; do not require it).
   - Call it from `prepare_local_tui_server` right after
     `reap_orphaned_servers(&cwd)` (`main.rs:1231`) and from
     `debug servers --clean` (`main.rs:5690`).
4. **Regression tests.** Unit-test the invocation matcher and orphan predicate
   with synthetic `ps`/`/proc` fixtures. Add a test that a dropped
   `PluginSubprocess` leaves no live child where the runtime is fake-able; if a
   real runtime is required, mark it ignored and document the manual check.

### Gate 1 verification (must pass)

```sh
cargo fmt --check
cargo clippy -p opencode-plugin -p opencode-cli -- -D warnings
cargo test -p opencode-plugin --lib
cargo test -p opencode-cli --lib
```

Manual on a Linux host (mb1):
1. `pgrep -af plugin-host.ts` before/after a normal quit -> zero leftovers.
2. `SIGKILL` the `serve` process -> plugin-host children exit within ~2s
   (PDEATHSIG) or are reaped on the next `ort` launch.
3. `pgrep -af plugin-host.ts` shows nothing after the sweep.

---

## Gate 2 — BUG-103: per-session memory bound

### Current state (already in the card)

- Server spawn: `spawn_detached_tui_server`
  (`crates/opencode-cli/src/main.rs:1364-1420`) sets only cwd/env/stdio; no
  `pre_exec`, no `RLIMIT_*`. Scope is `MemoryMax=infinity`.
- TUI already has an advisory monitor (`crates/opencode-tui/src/memory.rs`,
  `FEAT-090`) that prints `ort --session <id>` on server loss. The bound should
  feed that existing path; do not build a second resume surface.

### Step 0 — measure before capping (timeboxed)

Reproduce/attribute the ~30 GB before choosing a number. A 30 GB *leak* must not
be hidden by a cap.

On mb1, during a long session:
```sh
pid=$(pgrep -f 'opencode-modded.* serve' | head -1)
watch -n 5 "grep -E 'VmRSS|VmSize' /proc/$pid/status; cat /proc/$pid/smaps_rollup | head -3"
pgrep -P "$pid" -af 'plugin-host.ts'
```
Record peak RSS and whether growth correlates with plugin-host count, large tool
output, or context. Write the finding into the card. If growth is a clear leak,
file a separate leak card and keep the bound as defense-in-depth.

### Implementation (chosen approach)

1. **New env:** `OPENCODE_SESSION_MEMORY_MAX_MB` (0/unset = disabled).
2. **Linux primary:** when set and `systemd-run` is available, spawn the server as
   a transient user scope that bounds the whole tree (server + plugin children):
   ```text
   systemd-run --user --scope --unit=ort-session-<port> \
     -p MemoryMax=<N>M -p MemorySwapMax=0 -- <exe> serve --port <p> ...
   ```
   Track the scope so `LocalTuiServer::stop`/`Drop` and `/detach` behave the same
   (kill the unit or the scope, not just `systemd-run`'s pid). If `systemd-run`
   is unavailable, fall back to (3).
3. **Fallback / macOS:** apply `RLIMIT_AS` (and `RLIMIT_DATA` where useful) with
   `pre_exec` in `spawn_detached_tui_server`; also apply the same limit in
   `PluginSubprocess::spawn` so children inherit the same per-process bound.
   Document that this is per-process, not aggregate — macOS has no cgroup.
4. **Limit-hit behavior:** the server dies; the existing `TuiExit::ServerLost`
   path prints `ort --session <id>`. Verify it, do not duplicate it.
5. **Default:** leave disabled (`0`) in ORT so the launcher decides. The
   standards `ort()` function reads `opencode/host-limits.json` and passes the
   per-host value (out of scope here; cross-link the standards card).

### Gate 2 verification (must pass)

```sh
cargo fmt --check
cargo clippy -p opencode-cli -p opencode-tui -- -D warnings
cargo test -p opencode-cli --lib
cargo test -p opencode-tui --lib
```

Manual on mb1:
1. Launch with `OPENCODE_SESSION_MEMORY_MAX_MB=2048` and run a memory-heavy turn.
2. The session is killed/limited; `redis-server` and other co-located services
   stay alive; the TUI prints the `ort --session <id>` resume hint.
3. Unset the env -> no behavior change (vanilla parity for non-opted-in hosts).

---

## Evidence to record when closing each card

- Reproduction command and observed output.
- Root cause (BUG-102 already confirmed; BUG-103 measurement result).
- PR/merge commit.
- Verification transcript (gate commands + the manual host check).
- Card moved to `qa` with the QA report; only `done` after `ort-self-qa`.

## Product rules that bind this work

- `AGENTS.md`: work on `development`; `main` is release-only; never push to
  `main`. One PR per item.
- `invariants/runtime-lifecycle.md`: every `ort` launch starts a fresh server;
  only explicit detach leaves it alive; normal exit terminates it.
- Keep the fix in the owning crate; no cross-repo inheritance from
  `~/repos/opencode-modded`.

---

## Completion — 2026-12-15 (QA-lane audit)

- **BUG-102** — Done. Promoted `qa` -> `done` in the QA-lane audit; evidence:
  v0.1.18 deployed Linux QA on mb1 (reaper, SIGTERM shutdown, SIGKILL/PDEATHSIG)
  plus macOS runtime checks; PR #265 (`ff09c74`).
- **BUG-103** — Still in `qa`. Scope/teardown mechanism verified on deployed
  v0.1.18/mb1, but the interactive TUI run with
  `OPENCODE_SESSION_MEMORY_MAX_MB=2048` confirming the `ort --session <id>`
  resume hint on a bound breach remains unrecorded. Shipped v0.1.18; 90-day
  auto-close backstop 2027-03-12.
- Full triage: `work-logs/2026-12-15-qa-lane-audit.md`.

## Next Agent Instructions

**Current state:** BUG-102 is done; BUG-103 is merged/shipped and awaiting its
interactive TUI bound-breach QA on mb1. Handoff is partial, not archive-ready.
**Start here:** `boards/qa/BUG-103-unbounded-session-memory-host-oom.md` and
`work-logs/2026-12-15-qa-lane-audit.md`.
**Verify:** on mb1 with v0.1.18+, run a TUI session with
`OPENCODE_SESSION_MEMORY_MAX_MB=2048`, trigger a bound breach, confirm
co-located services survive and the TUI prints the `ort --session <id>` hint,
then promote BUG-103 to `done` (or let the 2027-03-12 auto-close apply).
**Known issues:** `OPENCODE_SESSION_MEMORY_MAX_MB` defaults to `0` in ORT;
standards launcher supplies the per-host value.
**Gates:** owner/live TUI check on mb1; no further code gate.
**Do not:** mark BUG-103 done from unit tests alone; do not touch `main`.
**References:** H-029, `invariants/qa/README.md`, PR #265/#266, `BUG-102`.

## Closeout — 2026-12-17

- `BUG-103` live bound-breach QA passed on `matrillobase1` (stable v0.1.21,
  rev `cd98299`): `OPENCODE_SESSION_MEMORY_MAX_MB=8192` from
  `opencode-config`/`host-limits.json`; server ran under
  `ort-session-3189.scope` with `MemoryMax=8589934592` and `MemorySwapMax=0`;
  a controlled >8 GiB server allocation triggered `CONSTRAINT_MEMCG` OOM
  (`oom_memcg=.../ort-session-3189.scope`, pid `3946710`) with no global OOM;
  `redis-server` and the other ORT sessions survived; TUI printed
  `ort --session ses_ae2dfe8ac078427caa3005bfdaa3916b`; transcript remained
  persisted; no orphan `plugin-host.ts` remained.
- `BUG-103` promoted `qa` -> `done` and moved to `boards/done/`. Standards
  `OPS-007` updated with the same live evidence and moved to its `done` lane.
- Handoff complete; moved to `handoffs/archive/`. H-029 has no remaining gate.
