---
id: "H-037"
title: "Startup time-to-interactive-prompt - Handoff"
status: "ready"
created: "2026-12-26"
updated: "2026-12-26"
owner: ""
target: "development"
blocked_reason: ""
needs_human: ""
items: ["PERF-001", "BUG-143", "BUG-139"]
---

# Startup time-to-interactive-prompt - Handoff

## Objective

Make `ort`'s prompt input usable as fast as possible: launch -> the user can
type and submit the first prompt. Agent-start latency after submit is not the
target. Measure first, then remove server/session/bootstrap work from the
first-paint critical path.

Umbrella: `BUG-139` (`refinement`). Implementation cards: `PERF-001` then
`BUG-143` (`todo`).

## Owner decisions (2026-12-26)

- Startup/TTI is the immediate priority (`BUG-139` is `P0`).
- The first prompt must be sendable immediately; waiting for the agent to begin
  is acceptable, but waiting to send is not.
- Offload non-essential startup work to the background; bounded waits; no silent
  blocking.
- TTI budget: warm <= 2 s, cold <= 5 s, never slower than vanilla on the same
  machine. Adopted per the owner's "go with recommended"; if evidence shows a
  floor above this, record it and propose a revised budget instead of silently
  missing it.
- One implementation pass covers both cards; one card = one branch = one PR,
  merged to `development` as soon as locally verified. QA runs on merged
  `development`, never on a PR branch. Never merge to `main`.
- Do not modify the launcher in `~/standards` (cross-repo). If the launcher is
  measured as a major cost, file a standards-side card and report it.

## Measured/verified starting point

The card contains the full evidence; the short version:

- The server `/health` wait (90 s timeout) gates TUI start
  (`crates/opencode-cli/src/main.rs:1120`, `:1836`).
- `--continue` opens the DB in the CLI before the TUI
  (`crates/opencode-cli/src/main.rs:1782-1805`).
- `App::new` runs up to 4 s of auxiliary HTTP refresh and syncs initial session
  history before the first draw (`crates/opencode-tui/src/app/app.rs:61`,
  `:441-500`); `App::run` draws after construction (`:506`).
- No TTI instrumentation exists today; `tui.log` has loop/draw counters only.

Do not re-litigate `BUG-090`/`BUG-092`; they are done. Preserve their fixes.

## Execution order (do not skip)

1. **PERF-001 — measure.**
   Add the startup phase markers (CLI, TUI, server best effort) and
   `scripts/measure-startup-tti.sh`. Capture a baseline on at least one macOS
   and one Linux machine, warm and cold where practical. Record the table on
   `PERF-001`. Merge.
2. **BUG-143 stage A — prompt-first TUI.**
   Draw/accept input before auxiliary refresh and initial history; defer both.
   Measure; record.
3. **BUG-143 stage C — session resolution off the draw path.**
   Explicit `--session` immediate; `--continue`/DB lookup in background.
   Measure; record.
4. **BUG-143 stage B — decouple TUI start from `/health`.**
   Start TUI after port selection + spawn, connect asynchronously, queue the
   first submit until ready, send exactly once, surface failure without losing
   input. Measure; record.
5. Update `BUG-143` and `BUG-139` with the final before/after table, PR links,
   and any remaining gap. Move each implementation card to `qa` after merge
   (merged, awaiting owner testing).

If stage B is too large for one PR, land A+C, keep B as a linked follow-up card,
and report the measured TTI gap. Do not declare the budget met without the
harness numbers.

## Implementation map

- `crates/opencode-cli/src/main.rs`
  - timestamps: entry, config, reap, port, spawn, health ready, session resolved
  - `run_tui`, `prepare_local_tui_server`, `wait_for_server_ready`,
    `resolve_requested_session`
- `crates/opencode-tui/src/trace.rs`
  - startup marker API; one bounded line; `OPENCODE_STARTUP_TRACE=0` kill switch
- `crates/opencode-tui/src/app/app.rs`
  - `App::new` bootstrap ordering, first draw, prompt-ready, submit markers
  - initial session history load moved off the pre-draw path
  - connecting/loading state; first-submit queue
- `crates/opencode-server/src/server.rs`
  - best-effort init phase durations (DB/migrations, registry, plugin host,
    listener); do not fake sub-timings
- `scripts/measure-startup-tti.sh`
  - isolated HOME/XDG (pattern: `scripts/qa/ort-qa-lib.sh`), PTY run, marker
    detection, `--runs`, `--json`, p50/p95, `--submit` with mock provider
- `README.md`/`wiki` only if behavior/opt-out needs documenting

## Design constraints / pitfalls

- Keep the prompt editable while connecting; never steal or drop typed input.
- Queueing must be idempotent: one submit -> one delivery, bound to the resolved
  session, no duplicate on reconnect.
- Preserve `pending_initial_submit` (`-p`) semantics and model/agent overrides.
- Preserve detach/attach and `server_lost` recovery; do not regress the
  BUG-130 dead-child fast-fail path.
- Keep the existing `BOOTSTRAP_REFRESH_BUDGET` only as a safety net; it must not
  run before first draw.
- Do not add a second, independent health timeout; reuse/bound the existing one.
- The server still becomes ready on its own schedule; do not change its API
  semantics by pretending readiness earlier.
- No prompt text, secrets, or per-frame lines in startup traces.
- Follow `AGENTS.md`: administrative board work is allowed; code changes go
  through the normal PR flow. Do not touch unrelated worktree changes.

## Verification and evidence

- `cargo fmt --all --check`, targeted `cargo clippy`, targeted `cargo test`,
  and a release or QA debug build.
- `scripts/measure-startup-tti.sh --runs 5 --json` before/after on the same
  machine/build; record p50/p95 and phase breakdowns on the cards.
- Manual QA checklist:
  - cold launch with no server; type before ready; press enter; verify exactly
    one delivery after ready;
  - warm launch;
  - `--continue` on a large session;
  - kill the server child before ready; verify error + typed input retained;
  - detach/attach; permission and question prompts still work.
- Record machine, build/commit, warm/cold, and OS for every number.

## Board and git workflow

- Branch per card from `development`; PR into `development`; merge when local
  verification passes; delete the branch; return to synced `development`.
- Update the card with Dev Notes, PR link, merge commit, and evidence before
  moving it to `qa`.
- Keep implementation cards in `qa` (merged, awaiting owner testing) unless the
  card records a QA report; do not promote to `done` in this handoff.
- Keep `BUG-139` in `refinement`; update it with results and any follow-up
  cards. Do not implement code from the umbrella card.

## Stop conditions

- If measurement shows the launcher (`~/standards`) dominates TTI: stop, file a
  standards-side card, and report; do not edit `~/standards` from this repo.
- If stage B requires a larger architectural change than one PR can safely
  carry: land A+C, file B with the evidence, and report the gap.
- If TTI is already within budget before B, skip B and record the evidence.
- Never guess-fix a phase that the harness has not identified.

## Related

- `BUG-139` umbrella (`refinement`)
- `PERF-001` instrumentation/harness (`todo`)
- `BUG-143` prompt-first fix (`todo`)
- `BUG-090`, `BUG-092`, `BUG-130` prior startup/DB behavior
- `FEAT-102` telemetry (durable extension, if ever needed)
