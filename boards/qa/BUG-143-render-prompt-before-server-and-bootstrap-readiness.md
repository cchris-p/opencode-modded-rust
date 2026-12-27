---
id: "BUG-143"
title: "Render the prompt before server, session, and bootstrap readiness"
priority: "P0"
type: "bug"
area: "BUG"
spec: "invariants/runtime-lifecycle.md"
status: "qa"
created: "2026-12-26"
updated: "2026-12-26"
---

# Render the prompt before server, session, and bootstrap readiness

## Summary

Make the prompt input usable before the server is healthy, before the resume
session/history is loaded, and before auxiliary bootstrap refreshes run. The
user must be able to type and submit the first prompt immediately; any work not
needed to accept the prompt becomes background/lazy with visible connecting or
loading state.

Parent program: `BUG-139`. Measurement gate: `PERF-001` (must land first).
Handoff: `H-037`.

## Verified critical path (2026-12-26)

The current launch blocks the prompt at three separate layers:

1. **Server readiness gates TUI start.** `run_tui` awaits
   `prepare_local_tui_server` (`crates/opencode-cli/src/main.rs:1120`), which
   reaps orphans, chooses a port, spawns the server, and blocks on
   `wait_for_server_ready` with a 90 s timeout (`:1836`) before the TUI process
   path continues. DB open/migrations, provider registry, and plugin host all
   happen before `/health`.
2. **Session resolution opens the DB in the CLI process.** `--continue` calls
   `Database::new()` and queries session/run state before the TUI starts
   (`crates/opencode-cli/src/main.rs:1782-1805`).
3. **`App::new` does bootstrap work before the first draw.** It runs up to 4 s
   of auxiliary HTTP refresh (`BOOTSTRAP_REFRESH_BUDGET`,
   `crates/opencode-tui/src/app/app.rs:61`, sequence around `:441-484`) and
   synchronously syncs the initial session's full history
   (`sync_session_from_server`, around `:487-500`) before `App::run` draws
   (`:506`).

`PERF-001` must confirm the real per-phase cost on the target machines; these
are the code paths to fix, not a claim about their relative weight.

## Required changes

### A. Prompt-first TUI

- Construct the TUI and draw the prompt before any auxiliary refresh. Move the
  `refresh_model_dialog`/`refresh_agent_dialog`/`refresh_skill_list_dialog`/
  `refresh_session_list_dialog`/`refresh_theme_list_dialog`/`refresh_lsp_status`/
  `refresh_mcp_dialog` calls to the first tick or a spawned task; keep them
  bounded and visible when degraded.
- Do not block the first draw on initial session history. Render the shell
  (prompt, header/footer) immediately and load history asynchronously with a
  loading state; keystrokes must still be accepted.
- Preserve the existing behavior where an initial `-p` prompt auto-submits once
  the TUI is able to accept it.

### B. Decouple TUI start from server health

- After port selection and server spawn, start the TUI immediately with the
  known `base_url`; monitor `/health` asynchronously.
- Show an explicit connecting/degraded state instead of blocking. Keep the
  prompt editable.
- Queue the first submitted prompt locally until the server is ready, then send
  it exactly once to the resolved session. If the server fails or the readiness
  timeout expires, surface the existing BUG-130-style error (child exit + log
  tail) in the UI, without losing typed input.
- Keep detach/attach and `server_lost` recovery semantics intact.

### C. Session resolution off the draw path

- For explicit `--session`, use the id immediately; load its history in the
  background.
- For `--continue` (and any DB lookup), resolve the target in the background
  while the prompt is interactive. Bind a queued first prompt to the resolved
  session when it arrives; handle the no-eligible-session case without
  stranding typed input.
- Do not open a second SQLite handle in the CLI on the critical path if the
  server can answer the same question; if the direct open is kept, move it off
  the pre-draw path.

### D. Bounds and visibility

- Every remaining startup wait is small, bounded, and surfaces failure; no
  silent blocking.
- Emit the `PERF-001` startup markers for each phase so before/after and
  regressions are measurable.
- Keep one source of truth for timeouts; do not stack a new timeout on top of
  the existing 90 s health timeout without a reason.

## Non-goals

- Launcher/`~/standards` changes (cross-repo; document as a follow-up if a
  measured launcher cost remains).
- Model/provider call latency after submit, ScopeMux ranking/algorithm work, or
  DB schema changes.
- Changing server API semantics; the server still becomes ready when it becomes
  ready.
- Broad TUI redesign; this is a startup-ordering change plus the minimum loading
  state needed to be truthful.

## Acceptance criteria

- [ ] On macOS and Linux, `input_ready` TTI is within the accepted budget
      (warm <= 2 s, cold <= 5 s, never slower than vanilla on the same machine)
      with `PERF-001` evidence on this card.
- [x] The prompt accepts keystrokes before the server `/health` succeeds and
      before initial history/aux refresh completes.
- [x] A prompt submitted before readiness is queued, sent exactly once to the
      correct session after readiness, and never duplicated or dropped.
- [x] `--continue` on a large session shows an interactive prompt immediately;
      history loads with a visible loading state.
- [x] Server failure/timeout after the TUI starts surfaces the real error
      without hanging and without discarding typed input.
- [x] Existing BUG-122/BUG-130 behaviors (update dialog, dead-child fast-fail)
      and detach/attach still work.
- [x] Tests cover deferred bootstrap ordering, queue-until-ready delivery,
      async resume history, and the CLI/TUI handoff; `cargo fmt --check`,
      targeted `cargo clippy`/`cargo test` pass.

## Implementation notes

- `PERF-001` lands first; use its markers to capture a baseline, then measure
  after each stage (A, B, C) so a regression is attributable.
- The existing 4 s bootstrap budget (`BOOTSTRAP_REFRESH_BUDGET`) may stay as a
  safety net, but it must no longer run before first draw.
- Keep the first paint minimal: prompt + stable chrome. Deferred data can arrive
  on later ticks.
- If full B (queue-until-ready) is too large for one PR, land A+C first, keep B
  as a linked follow-up card, and record the measured TTI gap rather than
  declaring the budget met.

## Verification

- Build `target/release/opencode-modded-rust` (or the debug binary used by QA).
- Run `scripts/measure-startup-tti.sh --runs 5 --json` before/after on the same
  machine and record p50/p95 and phase breakdowns.
- Manual QA: launch with no server; type before the "ready" state; verify one
  delivery; launch `--continue` on a large session; kill the server child before
  ready and verify the error path; verify detach/attach.
- Targeted tests and `cargo fmt --all --check`.

## Related items

- `BUG-139` startup TTI umbrella (`refinement`).
- `PERF-001` TTI instrumentation and harness (`todo`) — prerequisite.
- `BUG-090`/`BUG-092` prior startup blocking fixes (done) — do not regress.
- `BUG-130` dead-child fast-fail (`qa`) — preserve the error path.
- `BENCH-005` ORT infrastructure/OS sensitivity (`todo`) — startup comparisons.
- `H-037` implementation handoff.

## TTI evidence (2026-12-26)

Debug builds (`cargo build -p opencode-cli`), `0.1.31`; measured source commit
`419f387` for the final stage. `PERF-001` harness `scripts/measure-startup-tti.sh`
(5 runs per cell; warm reuses one isolated HOME/DB, cold provisions fresh).

### Before / after (macOS `OIZG-REM-034`, macOS 26.7.3 arm64)

| Build | Mode | input_ready p50 | input_ready p95 | wall p50 | wall p95 |
|---|---|---|---:|---:|---:|---:|
| baseline (PERF-001 `84a2855`) | warm | 741.5 ms | 1077.2 ms | 768.9 ms | 1091.1 ms |
| stage A `d966a91` | warm | 393.8 ms | 1288.1 ms | 415.6 ms | 3596.6 ms |
| stage C `62273b1` | warm | 379.0 ms | 942.0 ms | 401.5 ms | 2385.0 ms |
| stage B final `419f387` | warm | **122.9 ms** | **180.9 ms** | **187.3 ms** | **880.5 ms** |
| baseline (PERF-001 `84a2855`) | cold | 1115.7 ms | 1157.5 ms | 1135.3 ms | 1184.8 ms |
| stage A `d966a91` | cold | 736.2 ms | 824.1 ms | 766.6 ms | 848.1 ms |
| stage C `62273b1` | cold | 742.9 ms | 827.2 ms | 766.2 ms | 859.4 ms |
| stage B final `419f387` | cold | **102.4 ms** | **102.9 ms** | **116.3 ms** | **117.0 ms** |

Final stage B extra runs (macOS): `--continue` input_ready 104.2 ms (wall
117.5 ms); `--submit` input_ready 111.2 ms, prompt accepted 115.9 ms, while
server total-to-listener was 457.0 ms.

### Final after (Linux `matrillobase1`, Linux 5.15 x86_64)

| Build | Mode | input_ready p50 | input_ready p95 | wall p50 | wall p95 | server total p50 |
|---|---|---|---:|---:|---:|---:|---:|
| baseline (PERF-001 `84a2855`) | warm | 2715.9 ms | 3510.9 ms | 2738.1 ms | 3548.7 ms | 1117.0 ms |
| stage B final `419f387` | warm | **497.4 ms** | **540.7 ms** | **535.7 ms** | **574.9 ms** | 296.2 ms |
| baseline (PERF-001 `84a2855`) | cold | 2867.3 ms | 2983.4 ms | 2904.5 ms | 3025.3 ms | 330.2 ms |
| stage B final `419f387` | cold | **507.5 ms** | **545.9 ms** | **539.8 ms** | **575.1 ms** | 357.0 ms |

Final phase p50 (macOS warm/cold): reap 100.9/80.8, port 101.0/81.0, spawn
101.6/81.6, tui_config 102.7/82.6, terminal 116.6/96.0, app_new 117.6/97.1,
first_draw/input_ready 122.9/102.4 ms. Server readiness (`cli_health_ready`) is
no longer on the pre-draw path; cold server total-to-listener was 420.0 ms p50
(444.3 p95) after input_ready. Linux final phase p50 warm/cold:
reap 163.7/154.2, port 163.9/154.6, spawn 166.1/156.3, terminal 208.0/196.6,
app_new 474.3/477.1, first_draw/input_ready 497.4/507.5; server total 296.2/357.0.

Absolute warm (<=2 s) and cold (<=5 s) budgets are met on both machines. A
same-machine ORT-vs-vanilla timing comparison was not run in this pass (the
existing `FUTURE-PROOFING-007` scoreboard owns that comparison).

### Vanilla comparison (2026-12-26)

Same machine `OIZG-REM-034` (macOS 26.7.3 arm64), vanilla
`~/.opencode/bin/opencode` 1.19.0, isolated HOME/XDG, PTY launch -> prompt
placeholder `Ask anything…` visible:

| Harness | Mode | p50 | p95 |
|---|---|---:|---:|
| vanilla OpenCode 1.19.0 | warm | 2836.8 ms | 3034.6 ms |
| vanilla OpenCode 1.19.0 | cold | 2826.3 ms | 2853.3 ms |
| ORT `419f387` | warm | **122.9 ms** | **180.9 ms** |
| ORT `419f387` | cold | **102.4 ms** | **102.9 ms** |

On macOS ORT is ~23x faster warm and ~27x faster cold than vanilla on the same
machine, satisfying "never slower than vanilla". On `matrillobase1` the available
vanilla binary (1.18.35) did not render its TUI under the scripted PTY because
OpenTUI blocks on terminal capability/color queries until a full terminal
emulator responds; Linux absolute warm/cold budgets are met, but the same-machine
Linux vanilla comparison was not captured in this pass (remaining with
`FUTURE-PROOFING-007` / `BENCH-005`).

## Manual QA (2026-12-26)

- Cold launch / type-before-ready: prompt `input_ready` at 155.9 ms; prompt
  accepted at 162.0 ms while server listener was not ready until 575.8 ms; after
  readiness the mock provider observed exactly **1** conversation request for
  the correct session (no duplicate, no drop). A second check measured
  input_ready 136 ms / accepted 142 ms with exactly one conversation request.
- Server child killed before ready: TUI stayed alive, logged
  `STARTUP server_failed=<exit status/SIGKILL>`, showed the BUG-130-style modal
  (`Local server failed to start`, exit status, server log path), and retained
  typed text in the prompt (restored queued input was rendered and editable).
- Detach/attach: `/detach` in an interactive shell returned the prompt while the
  detached server stayed `/health` 200; `attach <url>` started and reached
  `input_ready`.
- `--continue` persisted session: input_ready 122.8 ms, send accepted 250.8 ms,
  prompt delivered to the same session id (conversation count 2 total).
- Large `--continue`: seeded 3,002 messages / 2.5 MB store; input_ready
  118.0 ms, visible `Loading conversation…`, async paged load of 80 messages in
  23.5 ms with the session bound and prompt interactive throughout.
- Pending `--prompt` auto-submit with `--model mock/mock-model`: input_ready
  132.5 ms, accepted 141.2 ms, exactly one conversation request.
- Existing update dialog/error and dead-child fast-fail paths preserved;
  `--fork` guard unchanged.

## Implementation notes (landed 2026-12-26)

- Stage A: removed pre-draw bootstrap refresh and initial synchronous history
  sync from `App::new`; bootstrap prefetch now runs in a background thread after
  first draw/readiness, bounded by `BOOTSTRAP_REFRESH_BUDGET` as a safety net;
  initial history loads via background snapshot with `TranscriptLoadKind::Initial`
  loading indicator; configured model default is seeded before provider fetch so
  early queued prompts preserve the configured/override model.
- Stage C: `--session` is immediate; `--continue` DB lookup runs in a background
  task and the TUI shows `resolving previous session`; queued submits bind to the
  resolved session, create a new session when none is eligible, or restore input
  on failure.
- Stage B: CLI `prepare_local_tui_server` returns after spawn; the existing single
  90 s `/health` wait (with BUG-130 dead-child fast-fail) runs asynchronously and
  publishes `ServerReadiness`; TUI shows connecting/failed footer state, queues
  submits locally, delivers each once on ready, restores input and shows the
  BUG-130-style error on failure; detach/attach and `server_lost` semantics kept.
- Harness: records wall TTI at `input_ready` then waits for `STARTUP_SERVER`
  before stopping the PTY so stage B runs still verify server startup.

## Dev Notes (2026-12-26)

- Branch: `bug/BUG-143-prompt-first-startup`; commits `d966a91` (A), `62273b1`
  (C), `419f387` (B + model default); PR #327; merged to `development` in
  `2675a62` (2026-12-26).
- Tests: `cargo test -p opencode-tui` 364 passed (including queue/gate,
  restored-input, bootstrap-budget, transcript Initial loading/snapshot tests);
  `cargo test -p opencode-cli wait_for_server_ready_fails_fast_when_child_exits`
  passed; `cargo fmt --all --check`; `cargo clippy -p opencode-cli -p opencode-tui
  -p opencode-server --all-targets`; debug build.
- Remaining gap: same-machine vanilla TTI comparison not measured in this pass
  (tracked by `FUTURE-PROOFING-007` / `BENCH-005`); periodic 5 s aux tick
  refresh still performs synchronous auxiliary calls after TTI (existing
  BUG-092 behavior, outside the first-prompt path).
- Awaiting QA on merged `development` (PR #327, merge `2675a62`).


## Disposition

Open — filed 2026-12-26 from the owner's startup-latency report.
