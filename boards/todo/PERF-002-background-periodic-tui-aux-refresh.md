---
id: "PERF-002"
title: "Move periodic TUI auxiliary refresh and git branch detection off the event loop"
priority: "P2"
type: "bug"
area: "PERF"
spec: "invariants/runtime-lifecycle.md"
status: "todo"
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

- [ ] Tick refresh no longer performs blocking HTTP or `git` work on the event
      loop; results apply via an event.
- [ ] In-flight guard prevents overlapping tick refreshes; existing 5 s cadence
      is preserved.
- [ ] First draw no longer runs `git branch --show-current`.
- [ ] Unit tests cover the refresh-due/in-flight guard and existing TUI tests
      stay green.
- [ ] `cargo fmt --all --check`, targeted clippy/tests, and startup TTI harness
      remain within budget.

## Related items

- `BUG-139` startup TTI umbrella (`refinement`).
- `BUG-143` prompt-first startup (`qa`) — removed pre-draw bootstrap wait.
- `PERF-001` TTI instrumentation/harness (`qa`).
