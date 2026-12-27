---
id: "PERF-002"
title: "Move periodic TUI auxiliary refresh and git branch detection off the event loop"
priority: "P2"
type: "bug"
area: "PERF"
spec: "invariants/runtime-lifecycle.md"
status: "qa"
created: "2026-12-26"
updated: "2026-12-26"
---

# Move periodic TUI auxiliary refresh and git branch detection off the event loop

## Summary

The startup TTI work (`PERF-001`, `BUG-143`) removed all blocking auxiliary work
from the pre-draw path, but the TUI event loop still runs a synchronous
auxiliary refresh every 5 seconds and detects the git branch with a synchronous
`git` subprocess both before the first draw and on each tick.

## Evidence

- `crates/opencode-tui/src/app/app.rs` tick handler:
  `if self.last_aux_sync.elapsed() >= 5s` calls `refresh_session_list_dialog`,
  `refresh_skill_list_dialog`, `refresh_lsp_status`, `refresh_mcp_dialog`, and
  `detect_git_branch` synchronously inside `handle_event`.
- Each auxiliary call uses `AUX_TIMEOUT = 2 s` in `crates/opencode-tui/src/api.rs`;
  a degraded/slow server can therefore stall keystrokes, draws, and interrupts
  for up to ~8 s every 5 s after startup.
- `App::new` also calls `detect_git_branch` (a `git branch --show-current`
  subprocess) before terminal init/first draw, and the tick repeats it every 5 s.
- Startup TTI itself is within budget (BUG-143), so this is a post-TTI
  responsiveness follow-up, not an open TTI blocker.

## Required changes

- Move the periodic 5 s auxiliary refresh (`sessions`+`status`, `skills`, `lsp`,
  `mcp`) and git branch detection to a background worker that publishes results
  through the TUI event channel, with an in-flight guard and the existing
  bounded aux timeouts/budget safety net.
- Remove the pre-draw `detect_git_branch` call; fetch the branch in the initial
  background prefetch.
- Keep existing UI/dialog behavior; degraded endpoints log and toast as the
  initial background bootstrap does.

## Acceptance criteria

- [x] Tick refresh no longer performs blocking HTTP or `git` work on the event
      loop; results apply via an event.
- [x] In-flight guard prevents overlapping tick refreshes; existing 5 s cadence
      is preserved.
- [x] First draw no longer runs `git branch --show-current`.
- [x] Unit tests cover the refresh-due/in-flight guard and existing TUI tests
      stay green.
- [x] `cargo fmt --all --check`, targeted clippy/tests, and startup TTI harness
      remain within budget.

## Dev Notes (2026-12-26)

- Branch: `perf/PERF-002-background-aux-refresh`; commit `4241308`; PR #328;
  merged to `development` in `cfeb4c6` (2026-12-26).
- `crates/opencode-tui/src/app/app.rs`: removed pre-draw
  `detect_git_branch` from `App::new`; moved branch detection into the initial
  background bootstrap thread; replaced the synchronous 5 s tick calls
  (`refresh_session_list_dialog`, `refresh_skill_list_dialog`,
  `refresh_lsp_status`, `refresh_mcp_dialog`, `detect_git_branch`) with
  `spawn_aux_refresh_fetch`, an in-flight guarded background worker publishing
  `CustomEvent::AuxRefreshLoaded`; applied results through the existing
  `apply_bootstrap_data` path (`BootstrapData` gained `git_branch` and
  `budget_exhausted`; unused `refresh_lsp_status` removed).
- `crates/opencode-tui/src/event.rs`: added `AuxRefreshLoaded` and the
  `BootstrapData` fields; periodic refresh requests only sessions/status/skills/
  lsp/mcp/git branch, not providers/agents.
- Tests: `cargo test -p opencode-tui` 365 passed (includes new
  `periodic_aux_refresh_requires_interval_and_no_inflight_worker`; one unrelated
  layout test flaked once then passed on rerun), `cargo clippy -p opencode-cli -p
  opencode-tui -p opencode-server --all-targets`, `cargo fmt --all --check`,
  debug build; TTI harness warm p50 151.0 ms / p95 177.6 ms, cold p50 175.3 ms /
  p95 190.5 ms on `OIZG-REM-034` (within budget); 7.5 s idle run kept loop
  samples at 59-71 iterations/second past the 5 s refresh with no crash.
- Awaiting QA on merged `development` (PR #328, merge `cfeb4c6`).


## Related items

- `BUG-139` startup TTI umbrella (`refinement`).
- `BUG-143` prompt-first startup (`qa`) — removed pre-draw bootstrap wait.
- `PERF-001` TTI instrumentation/harness (`qa`).
