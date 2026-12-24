---
id: "BENCH-003"
title: "Define the harness comparison job config and run record"
priority: "P1"
type: "feature"
area: "BENCH"
spec: "wiki/harness-benchmarking.md"
status: "todo"
created: "2026-12-24"
updated: "2026-12-24"
---

# Define the harness comparison job config and run record

## Summary

Pin the model, harnesses, task slice, budgets, environment fingerprint, repeat count, and decision rule for the first harness-axis comparison.

Parent epic: `BENCH-001`

## Scope

Define the versioned job config and run record for the first harness-axis
comparison so results are reproducible, comparable, and attributable.

## Requirements

- One model version supported across the selected harnesses (candidate:
  Claude Opus 4.5 or GPT-5.2; decide from actual Harbor support).
- Five harnesses for the first slice: ORT, vanilla `opencode`, Codex CLI,
  Claude Code, and Terminus 2. Mini-SWE-Agent is an optional cheap baseline.
- 30 representative Terminal-Bench 2.0 tasks, three attempts per task, fresh
  sandbox per attempt.
- Pin reasoning effort, sampling, wall-clock/token/cost budgets, concurrency,
  retries, timeouts, and tool availability.
- Record the environment fingerprint: OS image/kernel, CPU, RAM floor and
  ceiling, disk, container runtime, sandbox provider, network policy.
- Record per trial: success/verifier result, harness version/commit, model and
  provider, tokens, cost, wall-clock, tool latency, peak memory, recovery
  outcome, and failure taxonomy.
- Pre-register the success threshold and decision rule; require confidence
  intervals and paired per-task differences.
- Reuse the `agent-benchmarks` run-record schema if it fits; otherwise document
  the divergence and keep one shared definition.
- Store the job config under version control and use Harbor's `--print-config`
  output as evidence.

## Acceptance criteria

- A committed job config reproduces the intended arms and task slice.
- A documented run-record schema covers every field above.
- A dry run / `--print-config` shows the expected treatments.
- The decision rule explicitly rejects sub-3-point wins without matched
  infrastructure and a confidence interval excluding zero.

## Non-goals

- Running the full comparison (that is `BENCH-004`).
- Creating a second benchmark schema when the existing one can be extended.
- Claiming results before the run exists.
