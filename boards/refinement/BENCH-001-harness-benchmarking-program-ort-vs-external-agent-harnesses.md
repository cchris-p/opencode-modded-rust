---
id: "BENCH-001"
title: "Harness benchmarking program: ORT vs external agent harnesses"
priority: "P1"
type: "epic"
area: "BENCH"
spec: "wiki/harness-benchmarking.md"
status: "refinement"
created: "2026-12-24"
updated: "2026-12-24"
---

# Harness benchmarking program: ORT vs external agent harnesses

## Summary

Build a controlled, reproducible program that benchmarks the ORT harness against vanilla opencode and external agent harnesses on the same model and tasks, then separates harness, model, and execution-environment effects.

## Why this exists

The harness substrate treats efficiency as a first-class, non-absorbable axis,
but the repo has no canonical way to compare ORT against other harnesses on the
same model and tasks. `FUTURE-PROOFING-007` compares ORT only against vanilla
OpenCode. `RESEARCH-010` is one adversarial external probe. External evidence
now shows that same-model harness changes can move benchmark scores by several
points, and that infrastructure resource configuration can move them by roughly
six points. Without a controlled benchmark program, "ORT is a better harness"
remains an architectural assertion.

## Boundary and ownership

This is a benchmark program, not an evaluation track. It follows
`~/standards/docs/evaluation-conventions.md`: tracks are methods (ORT sessions,
raven-1), goals are `product-improvement` or `fine-tuning`, and benchmark
comparison is promotion/application measurement after evaluation. Do not label
these comparison arms as evaluation tracks or contaminate raven-1 generation.

- ORT-specific comparison, ORT Harbor integration, and ORT product conclusions
  are owned here.
- General model task packs, Inspect-based evaluation, and fine-tuning evidence
  remain owned by `~/apps/agent-benchmarks` (`PROGRAM-001`).
- Task packs, run-record schemas, and reports are shared by reference where
  compatible.
- The canonical method is `wiki/harness-benchmarking.md`.

## Settled decisions

- **Contained here for v1.** Do not create a separate benchmark repo yet. The
  ORT Harbor adapter, pinned job configs, and reports live in this repo because
  the program answers an ORT product question and the related cards already
  have one owning board.
- **`agent-benchmarks` remains the general benchmark program.** Its Inspect
  suite owns general model task packs and fine-tuning evidence. This program
  references those definitions and does not fork them.
- **Extraction triggers.** Revisit placement only when a second product/harness
  reuses the adapter or runner; the suite becomes a standing platform with
  scheduling/CI and multiple maintainers; task packs or run-record schemas need
  to be shared by two or more repos and diverge from `agent-benchmarks`; or the
  local scripts start owning product behavior or non-benchmark secrets. Prefer
  moving into `agent-benchmarks` first; create a genuinely separate repo only
  if independent release/CI/access is required and `agent-benchmarks` is the
  wrong owner.
- Decision recorded 2026-12-24.

## Comparison axes

Each run declares exactly one axis and does not mix them in a ranking:

| Axis | Held constant | Variable under test | Interpretation |
| --- | --- | --- | --- |
| Harness | Model/provider/version, tasks, environment, budget, evaluator | Agent harness | Harness engineering |
| Product | Tasks, environment, budget, evaluator | Complete agent product | Product performance, not harness engineering |
| Infrastructure | Model, harness, tasks, budget, evaluator | Execution environment | Environment sensitivity |

## Program shape

1. **Integrate** — ORT as a pinned Harbor custom agent (`BENCH-002`).
2. **Control** — versioned job config, run record, and pre-registered limits
   (`BENCH-003`).
3. **Compare** — five harnesses, one model, a 30-task Terminal-Bench 2.0 slice,
   multiple attempts, identical sandboxes (`BENCH-004`).
4. **Attribute** — repeat one infrastructure slice at 1x / 3x / uncapped and
   measure OS/kernel/CPU/filesystem effects (`BENCH-005`).
5. **Expand** — only after the first pipeline is reproducible, add a second
   model, benchmark, or domain.

## Child cards

- `BENCH-002` Integrate ORT as a Harbor custom agent
- `BENCH-003` Define the harness comparison job config and run record
- `BENCH-004` Run the first five-harness Terminal-Bench comparison
- `BENCH-005` Measure ORT infrastructure and OS sensitivity

## Existing work this links

- `FUTURE-PROOFING-007` — ORT-vs-vanilla efficiency scoreboard; remains the
  product-fit and cost slice.
- `RESEARCH-010` — RuneBench adversarial probe; remains a separate capability
  and stability probe.
- `EVAL-001` — raven-1 evaluation track; separate method, not this program.
- `agent-benchmarks` `PROGRAM-001` — general task packs and Inspect suite.
- `wiki/agent-evaluation-strategy.md` — evaluation policy and harness
  efficiency context.

## Acceptance criteria

- A pinned ORT Harbor adapter passes `hello-world` and a Terminal-Bench smoke
  task.
- A versioned job config exists for the first five-harness comparison.
- The report records success, cost, latency, tokens, peak memory, recovery, and
  failure taxonomy with confidence intervals.
- The report states which differences are harness-caused, model-caused, or
  infrastructure-caused.
- At least one infrastructure slice is repeated at different resource
  configurations.
- Concrete ORT defects found by the comparison are filed as separate `BUG-*` or
  `FEAT-*` cards.
- Results are committed as a report, not only in chat.

## Non-goals

- A public leaderboard before reproducibility and disclosure are adequate.
- A permanent benchmark platform or CI benchmark.
- Tuning ORT to win a benchmark.
- Comparing unrelated models or silently attributing product results to the
  harness.
- Claiming a win from a single noisy run or a sub-3-point difference without
  matched infrastructure.
- Replacing the evaluation tracks or the agent-benchmarks suite.

## Next Agent Instructions

**Current state:** Method and program cards are committed; no benchmark
implementation has started.

**Start here:** `BENCH-002`. Read `wiki/harness-benchmarking.md` sections
"Runner: Harbor" and "ORT integration requirements".

**Verify:** run a `hello-world` Harbor trial through the new ORT adapter and
record the exact ORT version/commit and command.

**Known issues:** ORT is not a Harbor built-in agent; pin the binary and never
use the TUI or the user's host config. `BENCH-002` and `BENCH-003` gate
`BENCH-004`.

**Gates:** `BENCH-004` waits for a passing adapter smoke test and a versioned
job config. `BENCH-005` is an independent infrastructure slice.

**Do not:** create a separate repo, fork the `agent-benchmarks` suite, or claim
a win from one run or a sub-3-point difference without matched infrastructure.

**References:** `wiki/harness-benchmarking.md`, `BENCH-002` through `BENCH-005`,
`FUTURE-PROOFING-007`, `RESEARCH-010`.

## Open Questions

- Which model/provider gives the broadest stable harness support for the first slice?
- Which ORT capabilities are part of the product under test versus disabled for harness isolation?
- What is the smallest Terminal-Bench task slice with enough statistical power?
