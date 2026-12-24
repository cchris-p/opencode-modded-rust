---
id: "BENCH-005"
title: "Measure ORT infrastructure and OS sensitivity"
priority: "P2"
type: "research"
area: "BENCH"
spec: "wiki/harness-benchmarking.md"
status: "todo"
created: "2026-12-24"
updated: "2026-12-24"
---

# Measure ORT infrastructure and OS sensitivity

## Summary

Repeat one ORT benchmark slice at 1x, 3x, and uncapped resources, record the full environment fingerprint, and separate infrastructure-enforcement effects from OS/kernel/CPU effects.

Parent epic: `BENCH-001`

## Scope

Measure how execution-environment configuration changes ORT's benchmark result,
and separate that from harness quality.

Anthropic's infrastructure-noise study held the model, harness, and tasks
constant and found a six-point score gap between strict and uncapped container
resources, with infrastructure errors falling from 5.8% to 0.5%. This card
reproduces the relevant slice for ORT and adds the system measurements the
study did not cover.

## Requirements

- Repeat one ORT comparison slice at 1x, 3x, and uncapped resources, with a
  guaranteed allocation and a separate hard ceiling.
- Record OS image/version, kernel, libc, container runtime, sandbox provider,
  CPU model/architecture, cores, RAM, disk type, and network policy.
- Capture `hyperfine`, `fio`, `sysbench`, `iperf3`, `pidstat`, and `perf`
  measurements where they are meaningful.
- Correlate infrastructure errors, resource kills, and score changes.
- Repeat a vanilla `opencode` slice on the same infrastructure as a control.
- Recommend the default benchmark resource configuration and the conditions
  under which scores are comparable.

## Acceptance criteria

- A committed report shows score and infrastructure-error deltas across the
  resource configurations.
- The environment fingerprint is complete enough to reproduce the sandbox.
- The report distinguishes resource-enforcement effects from OS/kernel/CPU/
  filesystem effects.
- A default benchmark configuration is proposed for `BENCH-004` follow-ups.

## Non-goals

- Proving an "OS brand" effect from one machine.
- Changing ORT runtime defaults based on benchmark infrastructure.
- Optimizing the benchmark sandbox to inflate scores.
