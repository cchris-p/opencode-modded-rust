---
id: "BUG-145"
title: "Memory pressure on WSL shuts down the whole WSL VM/OS instead of terminating only ORT sessions"
priority: "P1"
type: "bug"
area: "BUG"
spec: "invariants/runtime-lifecycle.md"
status: "refinement"
created: "2026-12-27"
updated: "2026-12-29"
---

# Memory pressure on WSL shuts down the whole WSL VM/OS instead of terminating only ORT sessions

## Intake

- Source: owner report 2026-12-27 while confirming `FEAT-090` low-memory warning works.
- Severity: P1 — whole-WSL/OS loss drops every session and co-located work
  instead of containing the event to an ORT session; affected host/timestamp
  evidence is still to be captured.
- Product: `opencode-modded-rust` (ORT memory bound + host containment on WSL).
  Host-side WSL/Windows exhaustion is standards-owned (`OPS-001`, `STD-235`).
- Related: `FEAT-090`, `BUG-103`, standards `OPS-007`.

## Summary

Owner reports that when the memory limit is reached on a WSL host, the entire
WSL VM/OS shuts down instead of only the ORT session(s) being terminated.
`FEAT-090`'s two-level low-memory warning is confirmed working, so the
Warning/Critical banner appears; the observed consequence is a full WSL/OS
shutdown.

## Is this expected behavior?

Not as ORT per-session behavior. Based on the current implementation:

- `FEAT-090`'s monitor (`crates/opencode-tui/src/memory.rs`) is advisory only:
  it samples `MemAvailable` (`/proc/meminfo` on Linux/WSL, best effort macOS),
  renders a Warning/Critical banner + toast, and emits telemetry events. It
  explicitly never terminates or limits a session.
- `BUG-103`'s bound (`crates/opencode-cli/src/session_memory.rs`,
  `crates/opencode-plugin/src/memory.rs`) is active only when
  `OPENCODE_SESSION_MEMORY_MAX_MB` is set. On Linux the primary path spawns the
  server under
  `systemd-run --user --scope --unit=ort-session-<port>.scope -p MemoryMax=<N>M -p MemorySwapMax=0`;
  a breach is a memcg OOM inside that scope (verified on mb1: only the server
  tree died; co-located services and other sessions survived). If a systemd user
  scope is unavailable, the fallback is a per-process `RLIMIT_AS` on the server
  and each plugin child (not aggregate). Neither path shuts down WSL/OS.
- `~/standards/opencode/host-limits.json` declares `session_memory_max_mb` only
  for `matrillobase1` (8192 MB); WSL hosts declare none, so ORT has no
  per-session bound armed on WSL by default.
- A whole-VM shutdown is a WSL/Windows host-level failure: the third failure
  mode in `~/standards/docs/wsl-host-lifecycle.md` — the WSL2 VM's memory is
  carved out of Windows RAM, and when Windows itself exhausts memory the VM is
  killed (Resource-Exhaustion-Detector Id 2004, journal stops mid-line, no guest
  OOM-kill, new `boot_id` on next boot). WSL 2.4.11 also terminates the distro
  on a host-side termination (`STD-235`). The guest cannot enforce host-level
  memory. So "entire WSL/OS shuts down" is expected at the WSL/Windows layer
  under host-wide exhaustion, not an action taken by ORT's limit.

Open question to resolve with evidence: was a per-session bound active on the
affected WSL host when this happened? If a declared bound/scope was active and
the WSL VM still died from guest OOM, ORT containment is broken; if no bound was
declared and the Windows host was starved, it is the documented host-exhaustion
class and needs host-side containment (preflight / host RAM / WSL memory
policy), not an ORT crash.

## Evidence to capture (before fixing)

- Affected host and timestamp; `hostname -s`; `opencode-host-limits | grep <host>`;
  whether `OPENCODE_SESSION_MEMORY_MAX_MB` was set in the `ort` shell (source
  `~/standards/opencode-config`).
- Was the server under an `ort-session-<port>.scope`? `cat /proc/<server-pid>/cgroup`,
  `systemctl --user show ort-session-<port>.scope -p MemoryMax,MemoryCurrent,LoadState`;
  if absent, `systemctl --user is-system-running` / `systemd-run --version`
  (WSL systemd availability) and whether the RLIMIT_AS fallback was in effect.
- Guest `journalctl -k -b -1` for `oom-kill` / `CONSTRAINT_MEMCG` vs no OOM;
  `journalctl -b -1` tail; `/proc/sys/kernel/random/boot_id`.
- Windows System log `Microsoft-Windows-Resource-Exhaustion-Detector` Id 2004 and
  `dwm.exe` crashes; `.wslconfig` memory setting; `free -m` before the event.
- Observed TUI exit output: did it print `The local ORT server stopped
  unexpectedly` + `ort --session <id>`, or did the whole terminal/VM disappear?

## Investigation / Fix Plan

1. Attribute the observed shutdown with the evidence above (ORT scope breach vs
   guest OOM vs Windows-host exhaustion/WSL termination).
2. If an ORT-bound scope is involved or desired on WSL: verify
   `systemd-run --user --scope` + `MemoryMax` works under WSL (`systemd=true`,
   user manager reachable) and that a breach kills only the server tree + plugin
   children, leaving the WSL VM and other sessions up, and prints the resume
   hint. If a systemd user scope is unavailable, record that RLIMIT_AS is
   per-process and does not bound aggregate session memory; decide whether to
   declare `session_memory_max_mb` on WSL hosts and/or enable systemd.
3. If a session bound is meant to be the containment mechanism on WSL, propose
   the minimal product change (scope/cgroup or aggregate bound, or a clearer
   warning/error) without pretending the guest can enforce host RAM.
4. Host-side exhaustion/WSL VM termination stays with standards: link `OPS-001`
   (WSL host exhaustion on xp-farmer, hold), `STD-235` (WSL termination),
   `OPS-007`/host-limits; do not edit `~/standards` from this repo.
5. Record findings and any shipped fix with QA evidence on a WSL host.

## Acceptance

- [ ] The reported WSL shutdown is attributed to a concrete layer (ORT scope
      breach, guest OOM, WSL lifecycle, or Windows-host exhaustion) with evidence.
- [ ] If a bound is configured on a WSL host, a breach terminates only the
      bounded ORT session tree (server + plugin children) while the WSL VM and
      co-located sessions survive, and the resume hint prints.
- [ ] If host-level exhaustion is the cause, the card records that ORT cannot
      enforce it and links the standards-owned host-side prevention; no ORT code
      claims to fix host RAM.
- [ ] Telemetry (`runtime_event` cap_breach/server_lost) or logs distinguish a
      contained session kill from a host/VM termination where practical.

## Related items

- `FEAT-090` — two-level memory pressure warnings + server-crash resume (done;
  the advisory surface confirmed working; this card is its related follow-up).
- `BUG-103` — per-session memory cap / host OOM containment (done; systemd
  scope + RLIMIT_AS fallback).
- `FEAT-101` — paged/bounded transcript working set (done).
- `FEAT-106` — per-host runtime memory and active-session rollups (qa; relevant
  for measuring WSL hosts).
- standards `OPS-007` — wire per-session bound into host-limits/launcher (done;
  only `matrillobase1` declares 8192 MB).
- standards `OPS-001` — Prevent WSL VM crashes from host memory exhaustion on
  xp-farmer (hold).
- standards `STD-235` — Jasper WSL unexpected distro termination and reboot
  prevention (todo).
- standards `~/standards/docs/wsl-host-lifecycle.md` — WSL disappearance modes,
  including the third failure mode (host resource exhaustion).
- standards `~/standards/opencode/host-limits.json` — per-host limits (WSL hosts
  have no `session_memory_max_mb`).

## Disposition

Open — filed from owner report 2026-12-27; behavior question answered above;
awaiting affected-host evidence.

## Refinement In Progress — parked 2026-12-29

Owner direction (2026-12-29): this is **not** an advisory-only card. The goal is a
permanent host-memory protection: before the OS/WSL VM dies, ORT must terminate
all ORT sessions, and each affected tmux pane must show the session id that was
terminated plus an explicit reason and resume command. The warning must appear
earlier and there must be a safe buffer between warning and enforced termination.
It must work on macOS, Linux, and the Windows side (WSL).

Captured owner decisions (2026-12-29):

- **OS scope:** Linux + macOS + WSL host-memory signal. No native Windows build
  in this card.
- **Tiers:** adaptive percent with absolute floors — warning
  `max(2 GiB, 20% of total)`, emergency terminate `max(1 GiB, 10%)`, force-kill
  `max(512 MiB, 5%)`; keep existing MB env overrides and add terminate/force
  overrides.
- **Guard runtime:** embedded singleton per-user host coordinator in ORT; no
  boot/installable daemon.
- **Pane output:** TUI exit message in each pane + tmux fallback when a TUI is
  dead/hung; message carries that pane's session id, the explicit ORT
  memory-guard reason, and the resume command.
- **Recovery latch:** refuse new ORT launches until available memory recovers
  above the warning threshold (with a bounded cool-down), then clear
  automatically.

Remaining refinement work before implementation (do this next, not now):

- Rewrite Summary / Goal / Scope / Design / Acceptance / Verification around the
  above and remove the advisory-only framing as the answer.
- Settle the WSL host-memory signal source and freshness (read the standards
  `~/.cache/opencode/wsl-host-memory` read-only and/or an ORT-owned throttled
  probe), fail-open behavior when interop is unavailable, and staleness limits.
- Define exact latch semantics, cool-down, and any explicit override.
- Define host-wide discovery of ORT TUI + `serve` + plugin children, singleton
  election/coordination, kill order and grace (servers first, TUIs print, then
  force-kill), per-pane session-id source, and the tmux fallback mechanism and
  its limitations.
- Define cross-platform memory/process APIs and tests (Linux `/proc`, macOS
  `vm_stat`/`ps`/`lsof`, WSL host signal; no native Windows build).
- Decide the interaction with `BUG-103`'s per-session cap and whether it remains
  as a second layer.
- Confirm non-goals: vanilla `opencode` untouched; no native Windows; standards
  owns Windows-host RAM policy.

**Next agent:** read this card, finish the refinement into an
implementation-ready card, then move it out of `refinement`. Do not implement
from this parked state.