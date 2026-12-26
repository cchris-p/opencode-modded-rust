---
id: "BUG-139"
title: "Prompt input is blocked by startup work; time-to-first-prompt must be near-instant"
priority: "P0"
type: "bug"
area: "BUG"
spec: "invariants/runtime-lifecycle.md"
status: "refinement"
created: "2026-12-26"
updated: "2026-12-26"
---

# Prompt input is blocked by startup work; time-to-first-prompt must be near-instant

## Intake

- Source: owner report (2026-12-26), direct.
- Severity: P0 — startup latency is ORT's primary reason for existing. The
  predecessor startup defects (`BUG-090`, `BUG-092`) were `P1`; this is
  escalated because the owner now directs startup optimization as the immediate
  focus and reports up to ~30 s, sometimes worse than vanilla, on multiple
  machines.
- Product: `opencode-modded-rust` (ORT), launcher + TUI + server startup path.

## Summary

ORT startup is slow enough to block real use: on some machines the prompt input
box takes up to ~30 seconds to appear/become usable, sometimes worse than
vanilla OpenCode. ORT's primary value proposition is fast startup/time-to-work;
the first prompt must be sendable as soon as the TUI renders, with non-essential
work deferred to background.

This is the umbrella card for **time-to-interactive-prompt** (TTI): the time
from `ort` launch until the user can type and send the first prompt. Agent-start
latency after the prompt is sent is secondary.

## Split (2026-12-26)

This card is a program, so it now lives in `refinement` and owns two
implementation cards plus one handoff:

- `PERF-001` Instrument TTI with startup phase timing and a reproducible
  harness (`boards/todo/PERF-001-instrument-time-to-interactive-prompt.md`) —
  must land first; provides the before/after evidence gate.
- `BUG-143` Render the prompt before server/bootstrap readiness and defer
  startup work off the critical path
  (`boards/todo/BUG-143-render-prompt-before-server-and-bootstrap-readiness.md`)
  — the structural fix; the first version of it is scoped to one PR.
- `H-037` Startup time-to-interactive-prompt handoff
  (`handoffs/H-037-startup-time-to-interactive-prompt-handoff.md`) — one
  implementation pass covering both cards.

Do not implement this card directly. Work `PERF-001`, then `BUG-143`; if TTI
still misses the budget after them, add evidence-backed hotspot cards here and
link them.

## Owner report (2026-12-26)

- Prompt input can take up to ~30s on various machines.
- Sometimes worse than vanilla OpenCode.
- Required direction: optimize startup as much as possible, as soon as possible.
- Offload work to background where safe.
- The first prompt must be sendable immediately; time until the agent actually
  begins is less important than time until the prompt can be sent.

## TTI definition and proposed budget

TTI = launch -> prompt input accepts keystrokes and can send the first prompt.

Proposed budget (not yet confirmed by the owner; do not treat as fixed):
warm <= 2 s, cold <= 5 s, and never slower than vanilla on the same machine.
No agent-start-latency target is set by this card.

## Scope / required direction

1. **Measure TTI first.** Add a reproducible measurement for TTI on macOS and
   Linux. Record machine, build, workspace size, and warm/cold server state. Use
   it as the before/after gate before claiming a fix.
2. **Make prompt input render first.** The TUI should draw the prompt box and
   accept keystrokes before auxiliary/bootstrap work completes. No non-essential
   network, scan, catalog, provider, MCP/LSP, plugin, or workspace-index work
   may gate first paint or first prompt send.
3. **Audit the startup critical path.** Profile launcher and app paths: CLI
   arg/config loading, server spawn/attach, DB open/migration/WAL recovery,
   session/history load for the initial view, provider/model/catalog refresh,
   provider probes, MCP/LSP initialization, ScopeMux/workspace map/watcher
   prewarm, plugin host startup, update checks, and TUI bootstrap calls.
4. **Move work off the critical path.** Background or lazily load anything not
   required to accept the first prompt. Show explicit loading/degraded state
   where needed; never block input silently.
5. **Bound every remaining startup wait.** Any remaining network/disk/subprocess
   wait on the critical path must have a small timeout and fail open/degrade.
6. **No correctness regressions.** Deferring work must preserve session
   selection, model/provider correctness, permissions, and workspace
   intelligence fallback behavior. Deferred failures must be visible in logs and
   non-blocking UI state.

## Candidate hotspots to verify (evidence needed before fixing)

- TUI bootstrap/client-server handshake and synchronous calls before first draw
  (predecessor: `BUG-092`).
- Remote provider probes or model catalog fetches on launch (predecessor:
  `BUG-090`; `START-031` refresh policy; update checks are already documented as
  non-blocking in `README.md` and must stay that way).
- Session DB open/migration/WAL checkpoint/recovery on large local stores
  (`BUG-093` WAL growth; `BUG-130` malformed-DB hang).
- Session list/history loading for the home/resume view; avoid eager
  full-history work before the prompt (`FEAT-101`/`FEAT-102`).
- ScopeMux map build/relevant-repo scan prewarm (`BUG-116`, `SCOPE-021`) must
  remain non-blocking and bounded.
- MCP/LSP/plugin initialization, and local server spawn/reuse/port selection
  (`BUG-092`).
- Launcher cost in `~/standards/opencode-config` (cross-repo context only; see
  "Cross-repo note").

These are suspects, not conclusions. Each claimed hotspot must be measured with
timing/trace evidence before a fix.

## Acceptance criteria

- [ ] TTI is measured on representative macOS and Linux machines and recorded
      before/after on this card.
- [ ] Prompt input is usable within the confirmed budget (proposal above) and is
      not slower than vanilla on the same machine.
- [ ] First prompt can be typed and sent before background initialization
      completes; background work does not block input.
- [ ] No startup network call, provider probe, model catalog refresh, MCP/LSP
      init, ScopeMux scan/build, or plugin startup blocks first prompt.
- [ ] Large session DB / WAL state does not cause multi-second prompt blocking;
      any recovery/checkpoint work is bounded/backgrounded with visible status.
- [ ] Startup timing is instrumented (TTI + phase breakdown) so regressions are
      diagnosable from logs/telemetry.
- [ ] Tests or measured checks cover each fixed startup blocker where practical.

## Related items

- `BUG-090` ort startup blocks the prompt box on a synchronous remote-Ollama
  probe (`done`) — fixed a synchronous probe + blocking catalog fetch; same
  symptom class, keep this class off the critical path.
- `START-031` Auto-refresh the models.dev catalog for standing OpenAI parity
  (`qa`) — its refresh may run on startup and must stay non-blocking or TTI
  regresses.
- `BUG-092` ORT startup takes up to ~1 min on lapis (macOS); orphaned serve
  processes accumulate (`done`) — synchronous TUI bootstrap, macOS orphan reap,
  and port-scan fixes; direct predecessor. Includes the `BUG-082` orphan-reap
  work.
- `BUG-093` Session persistence rewrites every message, driving the 279 GB ORT
  WAL and DB contention (`done`) — WAL size/slow open/recovery startup risk.
- `BUG-130` ORT hangs on a malformed session DB instead of a clean start
  (`qa`) — DB startup failure mode can hang/block startup.
- `BUG-116` ScopeMux initial map build blocks the prompt turn (`qa`) — same
  "work blocks user progress" failure mode; map build must never block prompt.
- `SCOPE-021` Init-time workspace scan and refresh cadence (`qa`) — prewarm is
  allowed only when non-blocking and bounded.
- `FEAT-069` Profile ORT CPU hotspots with Flameox perf capture (`todo`) —
  measurement/profiling companion for startup and turn workloads.
- `FEAT-102` Performance telemetry with long-session history, memory, and paging
  dimensions (`qa`) — telemetry substrate; may need startup/TTI dimensions.
- `FUTURE-PROOFING-007` Harness efficiency scoreboard against vanilla (`todo`) —
  startup time is an explicit scoreboard metric.

## Dedupe / relationship

This card is the owning end-to-end TTI card. `BUG-090`/`BUG-092` already fixed
specific blocking causes and are closed; this card prevents recurrence and
covers remaining/unknown startup work, so do not reopen or duplicate them. No
other open card was found that owns "time to usable prompt"; if one is found,
merge into this card rather than adding another.

## Cross-repo note

The launcher (`opencode-config`) and machine config live in `~/standards`;
cross-repo references here are for context and traceability only. Launcher
changes belong in that repo under its own rules, and no per-machine overrides
may be added here (`AGENTS.md` cross-repo boundary and centralized-config
invariant).

## Notes

- Do not treat "agent starts later" as acceptable if prompt send is also delayed.
- Prefer deleting work from the blocking path over layering more timeouts when
  possible.
- Any fix must carry before/after TTI evidence on the same machine/build.

## Disposition

Open — filed from owner report 2026-12-26.
