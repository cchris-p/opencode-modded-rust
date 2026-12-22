---
id: "EVAL-009"
title: "Pilot: raven-1 harness and agent-model stratification"
priority: "P2"
type: "research"
area: "EVAL"
spec: "wiki/agent-evaluation-strategy.md"
status: "todo"
created: "2026-12-22"
---

# Pilot: raven-1 harness and agent-model stratification

Parent: `EVAL-001`.

## Summary

Test raven-1 evaluation across harnesses and agent models to check whether
scores/results vary by the agent model/harness that produced the trajectory,
and validate the metadata capture needed to stratify future evaluations.

## Scope

- Select a small set of sessions stratified by harness (ORT vs vanilla
  OpenCode) and/or agent model/provider (record metadata via `EVAL-003`; use
  `mixed / not stratified` only when explicitly noted).
- Run the same product-improvement rubric/protocol as separate slices; pure
  raven-1 generation only; no ORT inside generation.
- Compare outcomes/agreement/evidence quality across harness/model slices;
  note systematic style preference or scoring bias if visible.
- Goal: `product-improvement` only; no fine-tuning findings/pooling.
- Record bounded report in catalog (`EVAL-005`) and recommendations for
  stratification rules.

## Acceptance criteria

- Harness/model metadata captured for each session slice (or gaps documented).
- Slice comparison report with limitations/noise caveats and recommendation on
  whether stratification is required for raven-1 interpretation.
- No cross-goal or cross-method pooling.
- Catalog entry created.

## Non-goals

- Choosing a default agent model or changing providers.
- Fine-tuning evaluation.
- Running ORT sessions track evaluation.

## Related

- `EVAL-001`, `EVAL-002`, `EVAL-003`, `EVAL-004`, `EVAL-005`, `EVAL-006`
- `~/standards/docs/evaluation-conventions.md` (record agent_model/project)
- `wiki/agent-evaluation-strategy.md#evaluation-tracks`
