---
id: "BUG-145"
title: "Host memory guard: terminate ORT sessions and print pane resume hints before the OS/WSL VM dies"
priority: "P1"
type: "bug"
area: "BUG"
spec: "invariants/runtime-lifecycle.md"
status: "todo"
created: "2026-12-27"
updated: "2026-12-29"
---

# Host memory guard: terminate ORT sessions and print pane resume hints before the OS/WSL VM dies

## Intake

- Source: owner report 2026-12-27 while confirming `FEAT-090` low-memory warning works.
- Severity: P1 — a whole-WSL/OS loss drops every session and co-located work
  instead of containing the event to ORT sessions.
- Product: `opencode-modded-rust` (ORT host-memory guard).
- Related: `FEAT-090`, `BUG-103`, standards `OPS-001`, `STD-235`, `OPS-007`.

## Summary

`FEAT-090` ships an advisory monitor (`crates/opencode-tui/src/memory.rs`): it
samples available memory, renders a Warning/Critical banner, and never acts.
`BUG-103`'s per-session bound (`crates/opencode-cli/src/session_memory.rs`) is
armed only where `OPENCODE_SESSION_MEMORY_MAX_MB` is set, and standards declares
it only for `matrillobase1`; WSL hosts have no bound.

The owner has decided this is **not** an advisory-only problem. ORT must run a
permanent, host-wide memory guard that, before the OS or WSL VM dies, (1) warns
early with a real buffer, (2) terminates **all** ORT sessions at an emergency
threshold, and (3) prints in every affected tmux pane the terminated session id,
the explicit ORT memory-guard reason, and the resume command. It must work on
Linux, macOS, and the Windows side through WSL; there is no native Windows build.

**Correct layer statement.** A WSL VM killed by Windows-host exhaustion (the
third failure mode in `~/standards/docs/wsl-host-lifecycle.md`, `OPS-001`) is a
host-level event the guest cannot prevent outright. The guard is the strongest
*guest-side* lever: it watches the Windows-host free-memory signal through WSL
interop and releases ORT memory (`vmmemWSL`) while there is still a buffer. It
does not, and must not claim to, enforce Windows RAM policy; that stays with
standards (`OPS-001`/`STD-235`/host-limits). Attribution evidence from the
original report remains useful for telemetry but no longer gates the fix.

## Goal

Ship an always-on, per-user host memory guard inside ORT that:

1. Samples guest-available memory (Linux `/proc/meminfo`, macOS `vm_stat`) and,
   on WSL, a fresh Windows-host free-memory sample.
2. Warns at `max(2 GiB, 20% of total)` and escalates at
   `max(1 GiB, 10%)` by terminating every ORT session on the host, then
   force-kills stragglers at `max(512 MiB, 5%)`.
3. Prints, in each affected tmux pane, that pane's session id, the explicit
   memory-guard reason, and a copy-pasteable resume command — from the TUI when
   it can still run, and through a tmux fallback when it cannot.
4. Refuses new ORT launches while the host is latched in recovery, then clears
   automatically once memory is safely above the warning threshold.
5. Leaves vanilla `opencode`, non-ORT processes, and co-located services
   untouched.

## Scope

### Product code (files/crates)

| File / crate | Work |
| --- | --- |
| `crates/opencode-util/src/memory_guard/` (new: `mod.rs`, `signal.rs`, `thresholds.rs`, `state.rs`, `registry.rs`, `proc.rs`, `tmux.rs`, `tests.rs`) | Guard core: sampling, thresholds, latch state machine, singleton election, session registry, host-wide process discovery, tmux fallback, message rendering. Shared by TUI and CLI (both already depend on `opencode-util`). |
| `crates/opencode-util/src/lib.rs` | `pub mod memory_guard;` and re-exports. |
| `crates/opencode-tui/src/memory.rs` | Delegate sampling/thresholds to `memory_guard`; add Emergency/Force display levels; host signal status; keep the banner API. |
| `crates/opencode-tui/src/lib.rs` | Add `TuiExit::MemoryGuard { session_id, reason }`. |
| `crates/opencode-tui/src/app/app.rs` | Poll guard state on the existing memory tick (`Event::Tick`, ~line 1489); exit through `TuiExit::MemoryGuard`; update the registry whenever `last_session_id` changes (currently `OPENCODE_TUI_ACTIVE_SESSION` at ~line 6762) and at startup. |
| `crates/opencode-cli/src/main.rs` | Start the guard for every ORT process (`tui`, default, `serve`); register `serve`; enforce launch refusal at `run_tui`/`run_server_command`; print the memory-guard exit message; reuse `LocalTuiServer` scope-stop; expose `debug memory-guard status|simulate`. |
| `crates/opencode-cli/src/server_lifecycle.rs` | Delegate to the guard's canonical TUI + serve + plugin-host enumerator in `memory_guard::proc` (required, not "where practical"), keep existing behavior/tests, and add a test that both paths classify the same process set so there is one source of truth. |
| `crates/opencode-cli/src/session_memory.rs` | Expose the scope unit name/stop path for the guard (no behavior change to BUG-103). |
| `crates/opencode-plugin/src/memory.rs` | No change; remains the per-session second layer. |
| `scripts/qa-memory-guard.sh` (new) | Repeatable, safe QA harness (dedicated tmux socket, forced thresholds, dry-run first). |

### Docs / invariants in this repo

- `README.md` "Memory pressure and session recovery": document the guard,
  thresholds, env overrides, refusal/recovery, and that vanilla is untouched.
- `docs/opencode-tui.md`: new levels/env.
- `invariants/runtime-lifecycle.md`: add the host-memory-guard invariant
  (enforcement is owned by the runtime, not the model) and the kill-order rule,
  and amend the "only detach leaves the launched server alive" guarantee with
  the host-memory-guard exception.
- `wiki/cli-surface.md`: the detach/exit section must state the same exception;
  otherwise the canonical lifecycle reference contradicts the guard.
- `invariants/qa/README.md` §Session Resource Containment: add the guard QA
  (forced emergency, pane notice, refusal/recovery) beside the BUG-103 bound.
- `docs/per-host-session-limits.md` / `FEAT-106`: cross-link the guard so the
  WSL per-session-bound question is not re-litigated independently.
- `boards/done/Add two-level memory pressure warnings and a graceful
  server-crash resume prompt.md` (`FEAT-090`) is history; do not rewrite it.

### Explicitly not in this repo

- No edits under `~/standards` (host-limits, `opencode-config`, `OPS-001`,
  `STD-235`, WSL docs). Any Windows-side RAM policy or per-host
  `session_memory_max_mb` rollout is a standards card.

## Design

### 1. Signals

| Platform | Guest signal | Host signal |
| --- | --- | --- |
| Linux | `/proc/meminfo` `MemAvailable`/`MemTotal` (existing parser) | n/a |
| WSL | guest `/proc/meminfo` (the VM's ceiling) | Windows free memory via interop: ORT-owned throttled probe plus the standards cache read-only |
| macOS | `sysctl -n hw.memsize` + `vm_stat` (existing parser) | n/a |

**WSL detection (read-only):** `WSL_DISTRO_NAME` set, or
`/proc/sys/kernel/osrelease` / `/proc/version` containing `microsoft`
(case-insensitive).

**WSL host probe (ORT-owned, primary).** Every 15 s the elected coordinator
runs the same PowerShell CIM query standards uses
(`Win32_OperatingSystem`), via
`/mnt/c/Windows/System32/WindowsPowerShell/v1.0/powershell.exe -NoProfile
-NonInteractive -Command ...`, with an 8 s timeout, and writes
`<guard_dir>/host-memory` atomically as:

```
<epoch> <free_kb> <total_kb> <free_pct>
```

Bytes are required for the absolute floors, which the standards cache does not
carry.

**Standards cache (read-only, secondary).** The guard never writes
`~/.cache/opencode/wsl-host-memory` (format
`<epoch> <free_pct> <gpu_free_mb|-> <top>`, written by
`_opencode_wsl_host_memory_probe` in `~/standards/opencode-config`). It may use
it only when the ORT probe is unavailable, and only as a percent signal.

**Freshness and fail-open.**

- Guest signal is in-process and always fresh (2 s cadence).
- ORT host probe: enforce only when age ≤ 45 s; warn only when age ≤ 180 s.
- Standards cache: enforce only when age ≤ 180 s; warn only when age ≤ 900 s.
- Clock going backwards, unparseable output, missing/non-executable
  `powershell.exe`, timeout, or non-zero exit ⇒ `host_signal: "unavailable"`.
  The guard then runs **guest-only** and records `host_signal: "unavailable"`
  in state plus one log line per 10 minutes. It must never treat a stale or
  missing host sample as healthy, and never enforce the host tier on it.
  (Example: `panda-express` has `[interop] enabled=false`; guest-only is the
  documented outcome there.)

The effective level is the **more severe** of the guest level and (when fresh)
the host percent level. Host percent tiers use the same 20% / 10% / 5% numbers
directly against `free_pct`.

### 2. Thresholds

Adaptive percent with absolute floors, computed from the *guest* `MemTotal`
(on WSL that is the VM ceiling; the host tier uses `free_pct`). An explicitly
set env value **replaces** that tier's adaptive default, preserving the existing
`FEAT-090` override behavior (raise or lower); ordering clamps still apply:

```
warning_default   = max(2 GiB,   total * 20 / 100)
terminate_default = max(1 GiB,   total * 10 / 100)
force_default     = max(512 MiB, total *  5 / 100)

warning_bytes   = OPENCODE_MEMORY_WARNING_MB    if set else warning_default
terminate_bytes = OPENCODE_MEMORY_TERMINATE_MB  if set else terminate_default
force_bytes     = OPENCODE_MEMORY_FORCE_KILL_MB if set else force_default
recover_bytes   = warning_bytes + max(256 MiB, total * 5 / 100)
```

- `OPENCODE_MEMORY_CRITICAL_MB` is accepted as a legacy alias for
  `OPENCODE_MEMORY_TERMINATE_MB` when the latter is unset (keep the old env
  working).
- Enforce ordering `force ≤ terminate ≤ warning`; if env values invert it,
  clamp upward and log once.
- Banner bands: **Warning** at `≤ warning_bytes`; **Critical** at
  `≤ terminate_bytes + max(512 MiB, terminate_bytes / 4)`; enforcement at
  `≤ terminate_bytes`; force at `≤ force_bytes`.

### 3. State machine, latch, cool-down, overrides

`normal → warning → enforcing → recovering → normal` in
`<guard_dir>/state.json`:

```json
{
  "schema": 1,
  "boot_marker": "linux-boot-id | macos-kern.boottime",
  "generation": 7,
  "phase": "normal|warning|enforcing|recovering",
  "tier": "warning|terminate|force",
  "reason": "guest available 780 MiB below terminate 1.0 GiB",
  "available_bytes": 817889280,
  "total_bytes": 8589934592,
  "warning_bytes": 2147483648,
  "terminate_bytes": 1073741824,
  "force_bytes": 536870912,
  "host_signal": "fresh|stale|unavailable",
  "host_free_pct": 7,
  "updated_at": 1798500000,
  "enforced_at": 1798500001,
  "completed": true,
  "coordinator_pid": 41234,
  "terminated": [
    {"pid": 5001, "kind": "serve", "session_id": null, "workspace": "/w/a", "port": 3187},
    {"pid": 5010, "kind": "tui", "session_id": "ses_abc", "workspace": "/w/a", "pane": "%7"}
  ]
}
```

- **Latch:** the first fresh sample at or below `terminate_bytes` (or host
  `free_pct ≤ 10`) sets `phase=enforcing`, increments `generation`, and is
  write-once. It never returns to `warning` directly; a bounce above the
  threshold during enforcement must not abort the sequence.
- **Confirm:** one fresh guest sample is enough; a host-only trigger needs a
  fresh host sample (≤ 45 s). No debounce on a stale signal.
- **Completion:** after the kill sequence, `completed=true`,
  `phase=recovering`, `enforced_at` set.
- **Recovery:** clears to `normal` only when (a) at least 30 s have elapsed
  since `enforced_at` (bounded cool-down) and (b) a fresh sample is above
  `recover_bytes`; otherwise it stays `recovering`. There is no fixed long
  timeout; a stuck coordinator is handled by takeover (§4).
- **Durability:** if the coordinator dies mid-`enforcing`, the next ORT process
  that takes over sees `phase=enforcing, completed=false` and finishes the
  sequence idempotently (same `generation`).
- **Overrides** (see §12): `OPENCODE_MEMORY_GUARD=0` disables enforcement and
  refusal but keeps warnings; `OPENCODE_MEMORY_GUARD_ALLOW_LOW=1` bypasses
  refusal for one launch; `OPENCODE_MEMORY_GUARD_CLEAR=1` clears a stuck
  `recovering` latch to `normal` (logged with pid/reason);
  `OPENCODE_MEMORY_GUARD_DRY_RUN=1` performs discovery, state, and logging but
  sends no signals.

### 4. Singleton election and coordination

Embedded per-user coordinator, no boot/installable daemon:

- Guard directory: `$XDG_RUNTIME_DIR/opencode/memory-guard` when set, owned by
  the user, and writable; otherwise `<cache_dir>/opencode/memory-guard`.
  Mode `0700`; files `0600`.
- Election: `coordinator.lock` opened `O_RDWR|O_CREAT`, then
  `flock(LOCK_EX|LOCK_NB)`. The holder is the coordinator and holds the fd for
  its lifetime, so death releases the lock automatically. The product is
  Unix-only (Linux/macOS/WSL), so `flock` is sufficient.
- Every ORT process that owns lifecycle (`tui`/default and `serve`) starts a
  guard thread; short-lived clients (`run`, `attach`) do not. Non-holders read
  `state.json` and attempt takeover only when the state is older than 15 s or
  `coordinator_pid` is dead; takeover re-reads the state and completes an
  unfinished enforcement.
- The coordinator writes state atomically (tmp + rename) on transitions and at
  most every 5 s otherwise. Followers never kill; they only report and exit
  when told.
- Same-UID only: the coordinator refuses to signal a process whose UID differs
  (checked with `/proc/<pid>/status` on Linux, `ps -o uid=` on macOS).
- Boot invalidation: a `boot_marker` mismatch (`/proc/sys/kernel/random/boot_id`
  on Linux/WSL, `sysctl -n kern.boottime` on macOS) discards the state as
  stale and starts at `normal`.

### 5. Session registry, session id, and pane discovery

Each ORT process writes a liveness record at `<guard_dir>/sessions/<pid>.json`
(removed on clean exit, pruned when the pid is gone or its exe is not ORT):

```json
{
  "pid": 5010,
  "kind": "tui|serve",
  "session_id": "ses_abc123 | null",
  "workspace": "/Users/u/project",
  "pane": "%7 | null",
  "tmux_socket": "/tmp/tmux-501/default | null",
  "tty": "ttys004 | null",
  "server_pid": 5050,
  "port": 3187,
  "started_at": 1798499000,
  "boot_marker": "..."
}
```

- **Session id source:** the TUI writes the record at startup and updates
  `session_id` wherever `last_session_id` changes (`app.rs` currently sets
  `OPENCODE_TUI_ACTIVE_SESSION` at ~line 6762). Before any session exists it is
  `null`; the message then uses `ort --continue`. No `/proc/<pid>/environ`
  scraping is needed.
- **Pane source:** `TMUX_PANE` at launch, verified with
  `tmux display-message -p -t <pane> '#{pane_id}'`; else map the TUI's
  controlling tty (`ps -o tty=`) to `tmux list-panes -a -F '#{pane_tty}
  #{pane_id} #{pane_current_command}'` (the standards helper's method); else
  `pane=null`.
- **tmux socket:** record the socket path from `$TMUX` by stripping its
  trailing `,<pid>,<session-index>` fields, so the fallback can address the
  right tmux server, including a dedicated `tmux -L <name>` QA server.
- **Linking serve to TUI:** the TUI records `server_pid`/`port` when it spawns
  the local server; a directly launched `serve` records itself with
  `session_id=null`.
- **Discovery is registry-first, scan-second.** The coordinator also scans for
  unregistered or older ORT processes using the same rules as
  `server_lifecycle` (Linux `/proc`; macOS `ps -ww -Ao
  pid=,ppid=,uid=,stat=,command=` + one `lsof -a -d cwd`), matched by exe
  basename `opencode-modded-rust`/`scopemux-code` plus a `tui`/`serve`/no
  subcommand. Unregistered TUIs still get terminated and mapped to a pane by
  tty; their session id is unknown and the resume hint is `ort --continue`.

### 6. Host-wide process discovery and kill targets

Targets, in this class only:

1. ORT TUI processes (registered or discovered).
2. ORT `serve` processes and their plugin-host children (matched by the loader
   script path AND an ORT server ancestor; never a bare `bun`/`node`).
3. Transient `ort-session-<port>.scope` units when the serve cgroup shows one;
   the port is parsed from the `serve --port` argv (or the registry record).

Never targeted: vanilla `opencode`, non-ORT servers, PID ≤ 1, other UIDs, and
the coordinator itself until its own exit turn. Detached (`/detach`) servers
**are** terminated: memory safety overrides detach, and this is documented.
Suspended (`T`) processes get `SIGKILL` directly (they cannot handle `SIGTERM`).
Older ORT binaries have no registry or guard; they are still discovered and
terminated, and only the tmux fallback can leave them a pane notice.

### 7. Enforcement sequence (kill order, grace)

`t0` = latch write. All steps are idempotent and keyed by `generation`.

1. `t0`: write `phase=enforcing`, reason, thresholds, and the discovered target
   list (largest RSS first for ordering/logging).
2. `t0 + 0`: **servers first** — for each ORT serve tree:
   `systemctl --user stop ort-session-<port>.scope` when scoped; otherwise
   `SIGTERM` the server pid and its plugin children. After 2 s, `SIGKILL`
   survivors; terminate `systemd-run` wrappers if still present.
3. `t0 + 0..8 s`: **TUIs print** — each TUI polls `state.json` at its 2 s tick
   (or sees `ServerLost`) and exits through `TuiExit::MemoryGuard`, restoring
   the terminal and printing the pane message (§8). The CLI's `ServerLost`
   branch also consults `state.json` and upgrades its generic OOM text to the
   guard reason when the guard caused it.
4. `t0 + 8 s`: `SIGTERM` any remaining ORT TUI; `t0 + 10 s`: `SIGKILL`.
5. `t0 + 10 s`: run the tmux fallback (§8) for every registered pane whose TUI
   did not exit/print, then append all outcomes to
   `<guard_dir>/terminated.log`.
6. Write `phase=recovering`, `completed=true`; telemetry `memory_guard_terminate`
   (or `_force_kill`) with the session ids and freed estimate.

Force tier (`available ≤ force_bytes` at latch time): skip the graceful grace
for TUIs (servers still stop first, but `SIGKILL` immediately) so the host gets
memory back fastest.

### 8. Pane output

**Primary (TUI alive enough to exit):** after `terminal::restore()`, the CLI
prints to the pane's tty (durable in scrollback):

```
ORT memory guard: terminated session ses_abc123.
Reason: <host|guest> available memory fell to 780 MiB, below the 1.0 GiB emergency threshold.
        All local ORT sessions were terminated to keep this host / WSL VM alive.
Resume:  ort --session ses_abc123
Your transcript is saved; nothing was lost.
```

Unknown session: `terminated the ORT session in this pane (no active session id).`
and `Resume: ort --continue`. Launcher selection reuses `resume_launcher()`.

**Fallback (TUI dead or hung), per recorded pane:**

1. `tmux -S <socket> display-message -d 20000 -t <pane> "<one-line notice>"` —
   transient status-line notice; works even while a TUI owns the tty.
2. If `display-message -p -t <pane> '#{pane_current_command}'` is a shell
   (`bash|zsh|sh|dash|fish`), append the durable multi-line notice with
   `tmux -S <socket> send-keys -t <pane> -l -- "<notice>"` then a separate
   `Enter` key. This is best-effort and is skipped for non-shell foregrounds.
3. Always append the full record to `<guard_dir>/terminated.log`.

Exact one-line notice:

```
[ORT memory guard] pane %7 session ses_abc123 terminated: available memory 780 MiB < 1.0 GiB emergency. Resume: ort --session ses_abc123
```

**Limitations (accepted and documented):** a pane whose command *is* the TUI
(no shell) closes when the TUI dies, so only the log remains; non-default tmux
servers without a recorded socket are unreachable; a hung pane whose foreground
program is not a shell gets only `display-message` + the log; `tmux` missing
from `PATH` disables the fallback entirely.

### 9. Launch refusal and recovery

Checked before any fresh server spawn (not for `attach`):

- `run_tui` before `prepare_local_tui_server`.
- `run_server_command` only when it is not TUI-parented (reuse
  `OPENCODE_TUI_PARENT_PID` as the discriminator), so a just-approved TUI's own
  child server is never refused mid-launch.

If `phase=recovering`, or the current fresh sample is below `recover_bytes`,
refuse with exit code 1 and print:

```
ORT memory guard: refusing to start a new ORT session.
Reason: the host is still recovering from a low-memory termination (780 MiB available,
        needs 2.3 GiB). Retry shortly, or bypass once with OPENCODE_MEMORY_GUARD_ALLOW_LOW=1.
```

Clears automatically when §3's recovery condition holds.

### 9.1 Governing contracts this changes (owner-directed, confirm at review)

The 2026-12-29 direction ("terminate all ORT sessions") authorizes the behavior,
but it changes two user-facing guarantees that must be amended in the same PR,
not left as silent drift:

- `invariants/runtime-lifecycle.md` and `wiki/cli-surface.md` both say only an
  explicit detach leaves a launched server alive. The guard terminates detached
  servers too (memory safety wins). Add the host-memory-guard exception; if the
  owner instead wants detached servers exempt, change this card's scope before
  implementation rather than weakening the guard silently.
- `OPENCODE_MEMORY_WATCH=0` currently disables the monitor. Under this card it
  disables only the banner; enforcement is disabled only by
  `OPENCODE_MEMORY_GUARD=0`. Document that explicitly (a user opting out of the
  banner is not opting out of termination).

### 9.2 Future-proofing

The guard is a runtime policy module, so it must satisfy the applicable
`invariants/future-proofing.md` rules: one owner (`memory_guard`), a kill switch
(`OPENCODE_MEMORY_GUARD=0`), a usage metric (`memory_guard_*` telemetry), and a
removal path that deletes the module and its two call sites without a core
rewrite. Record the eight-test check in the PR.

### 10. BUG-103 per-session cap

`BUG-103` **remains as the second layer**, unchanged:

- The guard is last-resort host protection and is intentionally blunt.
- The per-session cap (systemd scope `MemoryMax`/`MemorySwapMax=0`, or
  `RLIMIT_AS` fallback) prevents one session from exhausting the host first and
  keeps a breach contained to one server tree.
- The guard stops scoped trees with `systemctl --user stop`, so it also cleans
  up the cgroup state BUG-103 created.
- On WSL, `session_memory_max_mb` is currently undeclared (standards owns it).
  The guard is the only control that can react to the Windows-host signal; a
  standards card should consider declaring a WSL bound, but that is out of
  scope here.

### 11. Cross-platform memory/process APIs

| Need | Linux / WSL | macOS |
| --- | --- | --- |
| Guest memory | `/proc/meminfo` `MemAvailable`, `MemTotal` | `sysctl -n hw.memsize`, `vm_stat` |
| Boot marker | `/proc/sys/kernel/random/boot_id` | `sysctl -n kern.boottime` |
| Process list | `/proc/<pid>/{cmdline,status,exe,cwd,cgroup,stat}` | `ps -ww -Ao pid=,ppid=,uid=,stat=,command=` |
| cwd | readlink `/proc/<pid>/cwd` | one `lsof -nP -a -d cwd -p <pids> -Fn` |
| Scope stop | `systemctl --user stop ort-session-<port>.scope` | n/a |
| Signals | `libc::kill` (`SIGTERM`/`SIGKILL`), `flock` | `libc::kill`, `flock` |
| tmux | `TMUX_PANE` + `tmux` CLI | same |

No native Windows code path; non-Unix builds keep the existing no-op behavior.

### 12. Environment reference

| Variable | Default | Meaning |
| --- | --- | --- |
| `OPENCODE_MEMORY_WATCH` | `1` | Banner on/off (existing; does not disable the guard) |
| `OPENCODE_MEMORY_WARNING_MB` | adaptive `max(2 GiB, 20%)` | Replaces the warning threshold |
| `OPENCODE_MEMORY_TERMINATE_MB` | adaptive `max(1 GiB, 10%)` | Replaces the enforcement threshold |
| `OPENCODE_MEMORY_CRITICAL_MB` | — | Legacy alias for the terminate threshold |
| `OPENCODE_MEMORY_FORCE_KILL_MB` | adaptive `max(512 MiB, 5%)` | Replaces the force-kill threshold |
| `OPENCODE_MEMORY_GUARD` | `1` | `0` disables enforcement + refusal (warnings remain) |
| `OPENCODE_MEMORY_GUARD_ALLOW_LOW` | `0` | Bypass one launch refusal |
| `OPENCODE_MEMORY_GUARD_CLEAR` | `0` | Clear a stuck `recovering` latch to `normal` |
| `OPENCODE_MEMORY_GUARD_DRY_RUN` | `0` | Discover/log only; send no signals |
| `OPENCODE_MEMORY_GUARD_TEST` + `_FORCE_AVAILABLE_MB` / `_FORCE_HOST_PCT` / `_TEST_TARGETS` | unset | Test-only deterministic fault injection; ignored unless `_TEST` is set |

### 13. Observability

- Telemetry events: `memory_guard_warning`, `memory_guard_terminate`,
  `memory_guard_force_kill`, `memory_guard_refuse_launch`,
  `memory_guard_signal_unavailable`, each with thresholds and (where known)
  session ids/pids. These are distinct from BUG-103's `cap_breach`; FEAT-106's
  runtime rollups count `cap_breach` only. If guard kills should be visible in
  those rollups, file a separate additive FEAT-106 follow-up instead of
  silently overloading `cap_breach`.
- Durable files: `state.json`, `terminated.log`, `host-memory`, and
  `sessions/*.json` under the guard dir.
- `opencode-modded-rust debug memory-guard status` prints phase, thresholds,
  signals + ages, coordinator pid, and registered sessions.
- `debug memory-guard simulate --available-mb N [--host-pct N] [--dry-run]`
  writes a one-shot `inject.json`; the elected coordinator consumes it in place
  of its next sample and runs the normal path. This drives the state machine
  for QA without host pressure and without a direct state write from a
  non-coordinator.

## Acceptance criteria

- [ ] Thresholds are adaptive with floors and preserve the named env overrides;
      unit tests cover normal hosts, env inversions, and legacy
      `OPENCODE_MEMORY_CRITICAL_MB`.
- [ ] A warning banner appears at `max(2 GiB, 20%)` with at least the tier gap
      before enforcement on both a 16 GiB and a 64 GiB host.
- [ ] Under a forced emergency (safe threshold override, dedicated host), the
      guard terminates every ORT TUI + `serve` + plugin-host on the host and
      leaves vanilla `opencode`, a non-ORT `sleep`, and a co-located dummy
      service running.
- [ ] Each affected tmux pane shows its own session id, the explicit
      memory-guard reason, and the exact resume command, via the TUI print path;
      a dead/hung-TUI pane gets the `display-message` + `send-keys` fallback and
      the durable log.
- [ ] Exactly one coordinator exists with multiple ORT processes; killing the
      coordinator mid-run causes takeover within 15 s and one completed
      generation (no duplicate kills).
- [ ] Immediate relaunch after enforcement is refused with the recovery message;
      it clears automatically above `recover_bytes` after the 30 s cool-down,
      and `OPENCODE_MEMORY_GUARD_ALLOW_LOW=1` bypasses once.
- [ ] WSL: a fresh ORT host sample is used; a sample older than 45 s is not used
      for enforcement; `[interop] enabled=false` yields
      `host_signal=unavailable` and guest-only enforcement, logged once per
      10 minutes; the standards cache is read, never written.
- [ ] macOS: guest thresholds and termination work; process discovery uses
      `ps`/`lsof`; no scope calls are made.
- [ ] BUG-103 still bounds a session (`ort-session-<port>.scope` with
      `MemoryMax`), and the guard's stop uses the same scope path.
- [ ] Vanilla `opencode` and standards files are untouched; no native Windows
      build path is added.
- [ ] README, `docs/opencode-tui.md`, `invariants/runtime-lifecycle.md`,
      `wiki/cli-surface.md`, and `invariants/qa/README.md` describe the guard,
      the tiers, the overrides, the detach exception, and the limits.

## Verification

### Automated

```bash
cargo fmt --all --check
SCOPEMUX_SKIP_NATIVE_BUILD=1 cargo clippy --workspace --all-targets
SCOPEMUX_SKIP_NATIVE_BUILD=1 cargo test -p opencode-util -p opencode-tui -- --test-threads=1
./scripts/qa-memory-guard.sh --dry-run
```

Required unit coverage: `parse_meminfo`/`parse_vm_stat` (existing), WSL cache
(standard + malformed + stale), `ps`/`lsof` parsers, threshold math and
clamping, level selection (guest + host percent + staleness), state
serialization + boot invalidation, recovery predicate, registry round-trip and
pruning, election (lock held/denied/takeover), dry-run target ordering, and
message rendering with/without a session id.

macOS is not in PR CI test matrix; run the same `cargo test -p opencode-util`
locally on `j8rsxy` and record it.

### Manual matrix

1. **Linux (e.g. `matrillobase1`), safe override:** build with `ort-build`,
   confirm `opencode-ort-instances` shows only the QA sessions, start them
   normally in a dedicated tmux socket so each registers its session id, then
   trigger from another process with
   `opencode-modded-rust debug memory-guard simulate --available-mb 900`
   (dry-run first). Capture: pane messages, `tmux capture-pane -p -t %N`,
   `terminated.log`, before/after `state.json`, and
   `systemctl --user show ort-session-*.scope`.
2. **WSL with interop (`xp-farmer`):** run `opencode-host-memory`, then the
   same `debug memory-guard simulate --host-pct 3` host-tier trigger; verify
   `host-memory` freshness and that a stale sample is ignored for enforcement
   (edit the file's epoch in a scratch guard dir, never the standards cache).
3. **WSL without interop (`panda-express`):** verify
   `host_signal=unavailable`, guest-only enforcement still works, and the log
   line appears at most once per 10 minutes.
4. **macOS (`j8rsxy`):** run the forced guest test with the same pane and resume
   evidence; confirm no `systemctl` invocation.
5. **Recovery:** relaunch immediately (refused), then
   `OPENCODE_MEMORY_GUARD_ALLOW_LOW=1` (allowed), then wait for automatic clear
   and relaunch normally.
6. **Non-target safety:** a vanilla `opencode` process and an unrelated
   long-running `sleep`/dummy service survive every run.

### Evidence to attach to the card

Command output for the above, pane captures, `state.json`/`terminated.log`
excerpts, telemetry event lines, `boot_id` unchanged, and `journalctl -k`
showing no guest OOM (the guard acts before the killer). Real host-exhaustion
testing is never performed; the force env is the deterministic substitute.

## Non-goals

- Vanilla `opencode` is untouched; no behavior or files change for it.
- No native Windows build, service, or scheduled task in this repo.
- Windows-host RAM policy, `.wslconfig`, WSL lifecycle hardening, and any
  per-host `session_memory_max_mb` rollout stay in standards (`OPS-001`,
  `STD-235`, `OPS-007`, `host-limits.json`); no `~/standards` edits here.
- No boot/installable daemon; the coordinator is embedded and per-user.
- No guarantee that the WSL VM survives Windows side exhaustion caused by
  non-ORT apps; the guard only removes ORT's contribution.
- No partial termination policy: the owner direction is to terminate all ORT
  sessions at the emergency tier.
- No new model/tool authority: the guard is deterministic runtime code; the
  model cannot disable or widen it.

## Risks

- **False-positive termination** from a bad or over-counted available-memory
  sample (notably macOS `vm_stat`). Mitigation: large percent floors,
  guest+host cross-check, dry-run, `OPENCODE_MEMORY_GUARD=0`, and a 30 s
  recovery gate.
- **WSL host signal blind spots:** interop disabled, PowerShell broken/slow, or
  the VM is starved by Windows apps with no ORT growth. The guard degrades to
  guest-only and cannot prevent host death; that remains standards-owned.
- **Coordinator death mid-sequence** could leave sessions partially killed;
  takeover completes the generation idempotently, but there is a window.
- **tmux fallback limits:** panes that close with the TUI, non-default sockets
  without a recorded path, and non-shell foregrounds get only the durable log.
- **Killing a session mid-tool-call** is safe for transcripts (incremental
  persistence) but may leave an external side effect half-done; this is the
  same exposure as an OOM kill, just earlier and explained.
- **Detached servers** are killed despite `/detach`; document this as intended.
- **macOS process-tree cleanup** lacks cgroups; plugin-host orphans are handled
  by the existing reaper, and the guard kills discovered children explicitly.
- **Guard self-cost** is small but not zero (a thread + 2 s sampling + a 15 s
  PowerShell probe on WSL); probes are throttled and skipped when not WSL.

## Related items

- `FEAT-090` — two-level advisory warnings + server-crash resume (done; this
  card upgrades the surface into enforcement and keeps its banner/resume UX).
- `BUG-103` — per-session memory cap / host OOM containment (done; remains the
  second layer, and its scope-stop path is reused).
- `FEAT-101` — paged/bounded transcript working set (done; makes kills
  resumable).
- `FEAT-106` — per-host runtime memory and active-session rollups (qa; useful
  for measuring guard impact).
- `BUG-082` — orphaned `serve` reaping (the guard's discovery/termination
  composes with it).
- `BUG-102` — orphaned `plugin-host.ts` reaping (guard kills owned children,
  reaper catches the rest).
- `BUG-143` — interactive-first TUI launch/readiness (refusal must happen
  before the spawn, not stall the prompt).
- `BUG-130` — dead server child fast-fail (the readiness path the guard may
  race with).
- standards `OPS-001` — WSL VM crashes from host memory exhaustion on
  `xp-farmer` (hold; host-side policy).
- standards `STD-235` — WSL unexpected distro termination / reboot prevention.
- standards `OPS-007` — per-session bound wiring in `host-limits`/launcher
  (done; WSL hosts still declare none).
- standards `~/standards/docs/wsl-host-lifecycle.md` — third failure mode
  (Windows-host resource exhaustion).
- standards `~/standards/opencode/host-limits.json` and `opencode-config`
  (`_opencode_wsl_host_memory_probe`, `wsl_host_memory_preflight`,
  `~/.cache/opencode/wsl-host-memory`).

## Next Agent Instructions

This card is implementation-ready. Work it as a normal `board-item-to-pr` on
`development`; do not edit `~/standards`, and do not rename the card file.

1. **Guard core (`opencode-util`).** Build `memory_guard` in this order:
   thresholds/signals → state machine/election → registry → process discovery →
   tmux fallback → message rendering. Add the unit tests with each module; keep
   platform code behind `cfg(target_os)` and compile the macOS branch locally.
2. **TUI.** Make `MemoryMonitor` render `memory_guard` status (single sampler),
   add Emergency/Force levels, register/update the session id at the existing
   `last_session_id` site and at startup, poll the latch on the memory tick, and
   exit via `TuiExit::MemoryGuard`.
3. **CLI.** Start the guard for `tui`/default/`serve` (not `run`/`attach`);
   implement refusal before the spawn (skip TUI-parented `serve`); print the
   exact pane message on the memory-guard and upgraded `ServerLost` paths; wire
   the scope stop; add `debug memory-guard status|simulate`.
4. **Docs/contracts/invariant.** Update `README.md`, `docs/opencode-tui.md`,
   `invariants/runtime-lifecycle.md`, `wiki/cli-surface.md`, and
   `invariants/qa/README.md` with the tiers, overrides, kill order, detach
   exception, and deliberate limits (WSL host signal, tmux fallback, detach).
   Amend the two detach guarantees explicitly; do not leave them stale.
5. **QA.** `./scripts/qa-memory-guard.sh --dry-run` then the real forced test on
   a **dedicated** host/socket with no other ORT sessions; run the WSL both-ways
   and macOS checks; capture the evidence listed above. Real host exhaustion is
   never simulated by allocating memory.
6. **Gates.** Owner approval for any test that terminates sessions on a shared
   WSL host; a standards-side follow-up (new card in standards, not here) if the
   WSL `session_memory_max_mb` decision is wanted. No production release is
   implied by this card.
7. **If the design must change during implementation, update this card first**
   and keep the acceptance criteria truthful; do not silently narrow it.

## Planning audit — 2026-12-29

Cross-checked this card against `invariants/`, `wiki/cli-surface.md`, `docs/`,
`README.md`, and the related `FEAT-090`/`BUG-103`/`FEAT-106` cards.

- **Contract conflict found:** `invariants/runtime-lifecycle.md` and
  `wiki/cli-surface.md` both state that only an explicit detach leaves a
  launched server alive. The guard terminates detached servers too. This card
  now scopes both amendments and records the owner-confirmation gate in §9.1;
  the normative guarantee was not edited in this audit.
- **QA rulebook gap found:** `invariants/qa/README.md` §Session Resource
  Containment documents only the BUG-103 bound. The guard QA (forced emergency,
  pane notice, refusal/recovery) was missing from this card's scope; it is now
  required.
- **Single source of truth tightened:** process discovery must live in
  `memory_guard::proc` and `server_lifecycle` must delegate, with an agreement
  test; the earlier "where practical" wording could have produced two
  definitions of an ORT process.
- **Telemetry boundary clarified:** guard events are not `cap_breach`; FEAT-106
  rollups remain unchanged unless a separate additive follow-up is filed.
- **Stale status fixed:** `FEAT-106` referenced `FEAT-090` as `qa`; it is `done`.
- **Stale evidence pointers fixed:** brittle line numbers in
  `invariants/runtime-lifecycle.md` and `wiki/cli-surface.md` were replaced with
  symbol references (no rule changes).
- **Aligned, no action:** `FEAT-090` is correctly advisory history;
  `BUG-103` remains the second layer; `docs/per-host-session-limits.md` and
  FEAT-106's optional standards-side per-session-bound recommendation do not
  conflict with the guard.
- **Board observation, not a contradiction:** the board has 109 `qa` and 0
  `doing` cards; the QA invariant's 90-day backstop is not being applied
  visibly. No card was created or moved for this in the audit.

## Disposition

Ready for implementation. The original attribution question (ORT scope breach
vs guest OOM vs Windows-host exhaustion) is now a telemetry detail, not a
blocker: the owner direction is the permanent guard regardless of layer, and
the guard truthfully reports which signal fired.