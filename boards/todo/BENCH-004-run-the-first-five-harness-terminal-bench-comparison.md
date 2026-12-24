---
id: "BENCH-004"
title: "Run the first five-harness Terminal-Bench comparison"
priority: "P1"
type: "research"
area: "BENCH"
spec: "wiki/harness-benchmarking.md"
status: "todo"
created: "2026-12-24"
updated: "2026-12-24"
---

# Run the first five-harness Terminal-Bench comparison

## Summary

Run ORT, vanilla opencode, Codex CLI, Claude Code, and Terminus 2 on the same model and 30 Terminal-Bench tasks, then publish an attributed report with cost, latency, memory, and Pareto trade-offs.

Parent epic: `BENCH-001`

## Scope

Run the first controlled harness comparison and publish a report that separates
harness, model, and infrastructure effects.

Depends on `BENCH-002` (ORT adapter) and `BENCH-003` (job config and run
record).

## Requirements

- Run five harnesses on the same pinned model and the same 30-task
  Terminal-Bench 2.0 slice, three attempts each, in identical sandboxes.
- Include vanilla `opencode` and at least one minimal baseline (Terminus 2 or
  Mini-SWE-Agent).
- Report per-task and aggregate success with confidence intervals.
- Report cost per successful task, input/output/cache tokens, wall-clock,
  p50/p95 tool and turn latency, peak memory, and recovery rate.
- Report a failure taxonomy and representative trajectories where safe.
- Compute a Pareto frontier for success, cost, and latency; do not collapse
  them into one score.
- State attribution explicitly: harness-caused, model-caused, or
  infrastructure-caused.
- File concrete ORT defects as separate `BUG-*`/`FEAT-*` cards.

## Acceptance criteria

- The report is committed under `docs/benchmarks/<date>-<slug>/` with the job
  config and pinned versions.
- The exact commands and Harbor job IDs are recorded.
- Differences below the pre-registered threshold are reported as inconclusive.
- At least one ORT-specific finding is either fixed by a linked card or
  explicitly deferred with a reason.
- The report does not rank candidates on a single composite score.

## Non-goals

- A public leaderboard.
- Tuning either harness during the run.
- Expanding to a second model or benchmark before this run is reproducible.
- Replacing `FUTURE-PROOFING-007` or `RESEARCH-010`; this is the cross-harness
  comparison, not the product-fit or RuneBench probe.
