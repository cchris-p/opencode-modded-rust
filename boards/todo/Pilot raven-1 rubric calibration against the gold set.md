---
id: "EVAL-010"
title: "Pilot: raven-1 rubric calibration against the gold set"
priority: "P2"
type: "research"
area: "EVAL"
spec: "wiki/agent-evaluation-strategy.md"
status: "todo"
created: "2026-12-22"
---

# Pilot: raven-1 rubric calibration against the gold set

Parent: `EVAL-001`.

## Summary

Apply raven-1 rubric v2 to the human/board-adjudicated gold set and measure
whether its answers are trustworthy enough for advisory improvement signals.

## Scope

- Use `EVAL-004` gold set + rubric v2; pure raven-1 generation with helper v2
  (`EVAL-006`); `goal: product-improvement` only.
- Measure per question: agreement/precision/recall/calibration, evidence span
  validity, missing-evidence high-confidence rate, and false-positive/false-
  negative examples.
- Compare behavior across projects/agent models where labels allow; define
  evidence-required rules and question keep/revise/drop recommendations.
- Record results and limitations in the catalog (`EVAL-005`); no raw transcripts/
  answers committed.

## Acceptance criteria

- Calibration metrics reported per question with sample sizes and caveats.
- Clear keep/drop/reword recommendations feeding rubric v2/next revision.
- Explicit evidence/threshold rule for advisory flags; no auto-fail/auto-close.
- Catalog entry created; product and fine-tuning rubric results remain separate.

## Non-goals

- Training/fine-tuning or changing model weights.
- Using raven-1 as sole authority or replacing deterministic checks.
- ORT sessions track runs.

## Related

- `EVAL-001`, `EVAL-002`, `EVAL-004`, `EVAL-005`, `EVAL-006`, `EVAL-007`, `EVAL-008`
- `RESEARCH-011` — pilot baseline questions/failures
