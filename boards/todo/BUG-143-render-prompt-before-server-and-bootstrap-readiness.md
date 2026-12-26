---
id: "BUG-143"
title: "Render the prompt before server, session, and bootstrap readiness"
priority: "P0"
type: "bug"
area: "BUG"
spec: "invariants/runtime-lifecycle.md"
status: "todo"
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
- [ ] The prompt accepts keystrokes before the server `/health` succeeds and
      before initial history/aux refresh completes.
- [ ] A prompt submitted before readiness is queued, sent exactly once to the
      correct session after readiness, and never duplicated or dropped.
- [ ] `--continue` on a large session shows an interactive prompt immediately;
      history loads with a visible loading state.
- [ ] Server failure/timeout after the TUI starts surfaces the real error
      without hanging and without discarding typed input.
- [ ] Existing BUG-122/BUG-130 behaviors (update dialog, dead-child fast-fail)
      and detach/attach still work.
- [ ] Tests cover deferred bootstrap ordering, queue-until-ready delivery,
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

## Disposition

Open — filed 2026-12-26 from the owner's startup-latency report.
