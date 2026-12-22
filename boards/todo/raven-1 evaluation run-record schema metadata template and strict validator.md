---
id: "EVAL-002"
title: "raven-1 evaluation run-record schema, metadata template, and strict validator"
priority: "P1"
type: "feature"
area: "EVAL"
spec: "wiki/agent-evaluation-strategy.md"
status: "todo"
created: "2026-12-22"
---

# raven-1 evaluation run-record schema, metadata template, and strict validator

Parent: `EVAL-001`.

## Summary

Define and scaffold the raven-1 evaluation run-record schema: a machine-readable
record (JSON/YAML) plus markdown header template and a strict validator that
enforces the evaluation convention on every raven-1 run.

## Scope

- Required metadata: `track` (raven-1), `subbranch`, `goal`
  (`product-improvement` or `fine-tuning`), `rubric`/question-pack version,
  `project`, `agent_model` (or explicit `mixed / not stratified`), owner
  repo/board, corpus/session provenance, raven-1 model/version, endpoint, date,
  usage/cost.
- Validation gates:
  - reject missing/empty required metadata or unlabeled runs,
  - reject cross-goal pooling/mixed-goal results,
  - validate answer/evidence shape and evidence source/offset resolution,
  - ensure raw content/results stay out of committed artifacts,
  - emit a stable record that maps into the results catalog (`EVAL-005`).
- Markdown report/card header template matching the convention.
- Golden fixtures/tests for the validator (valid, missing metadata, cross-goal
  pollution, bad evidence offsets).

## Acceptance criteria

- Schema + markdown template documented and committed.
- Validator runs against the `RESEARCH-011` pilot output shape and a golden
  fixture; rejects invalid records with clear errors.
- A raven-1 run cannot be cataloged without a valid metadata record.
- Goal separation is enforced mechanically, not just by convention.

## Non-goals

- Writing a new judge or changing raven-1 questions (that is `EVAL-004`).
- Full-trajectory export (that is `EVAL-003`).
- Building the catalog UI/content beyond the record contract (`EVAL-005`).

## Related

- `EVAL-001`, `EVAL-003`, `EVAL-004`, `EVAL-005`, `EVAL-006`
- `wiki/agent-evaluation-strategy.md#evaluation-tracks`
- `~/standards/docs/evaluation-conventions.md`
- `.opencode/skills/raven-1-evaluation/SKILL.md`
