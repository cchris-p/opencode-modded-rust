---
id: "EVAL-005"
title: "raven-1 evaluation results library/catalog"
priority: "P1"
type: "feature"
area: "EVAL"
spec: "wiki/agent-evaluation-strategy.md"
status: "todo"
created: "2026-12-22"
---

# raven-1 evaluation results library/catalog

Parent: `EVAL-001`.

## Summary

Define and scaffold the results library/catalog where reported raven-1
evaluation results are indexed and retrievable, separate from raw private
transcripts/answers.

## Scope

- Choose and document a committed location/layout for reported evaluation
  summaries (and private/ignored location for raw outputs), with templates.
- Catalog record/index fields: `track`, `subbranch`, `goal`, `rubric` version,
  `project`, `agent_model` (or mixed), session/sample provenance (ids/systems/
  dates), model/endpoint/version, cost/usage, findings summary, evidence
  references, owner/date, links to source/v1 pilot and follow-up cards.
- Provide `goal` separation in layout/index: product-improvement results stay
  in ORT; fine-tuning-goal results are separate downstream promotion-side
  outputs in `agent-benchmarks`/`model-training` (linked, never pooled).
- Seed the catalog with the completed `RESEARCH-011` pilot summary (without raw
  transcripts/content) and leave slots for EVAL-007..010 reports.
- Keep raw answers/session content out of git; reports carry only bounded
  evidence/findings needed for review.

## Acceptance criteria

- Catalog index + report/record templates documented and committed.
- `RESEARCH-011` appears as the first catalog entry with correct track/goal/
  subbranch metadata.
- Product-improvement and fine-tuning result destinations are explicitly
  separate in the catalog.
- No raw transcripts, secrets, or content-heavy answer dumps are committed.

## Non-goals

- Building a UI/dashboard or analytics platform.
- Storing or indexing raw session corpora.
- Mixing goals or pooling consensus across goals.

## Related

- `EVAL-001`, `EVAL-002`, `EVAL-006`, `EVAL-007`, `EVAL-008`, `EVAL-009`, `EVAL-010`
- `docs/research/RESEARCH-011-raven-1-trajectory-evaluation.md`
- `~/standards/docs/evaluation-conventions.md`
