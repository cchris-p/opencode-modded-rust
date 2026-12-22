---
id: "START-023"
title: "Persist structured evaluation results"
priority: "P2"
type: "feature"
area: "START"
spec: "wiki/agent-evaluation-strategy.md"
status: "hold"
created: "2026-08-30"
---

# Persist structured evaluation results

## Summary

Store evaluation outcomes in a structured repo-local format so runtime regressions can be compared over time.

## Why this exists

The evaluation strategy needs more than anecdotal notes if the project is going to detect stage-specific regressions and compare runs consistently.

## Scope

- Define the minimum evaluation result schema.
- Capture pass or fail, failure stage, verification outcome, review outcome, and short notes.
- Keep the initial storage model lightweight and local-first.

## Done when

- A concrete structured result format exists.
- Repeated runs can be compared without re-reading freeform notes.
- The design does not depend on a large telemetry system.

## Related items

- `START-006` Define agent evaluation strategy
- `START-021` Define V1 evaluation task pack
- `START-022` Define review quality rubric and fixtures

## Notes

- Start simple. A durable local artifact is more important than ambitious analytics.
- Blocked on defining evaluation situations from real transcript evidence first.
- Do not lock the result schema until all generated transcripts and the collected OpenCode OG sessions have been reviewed for the kinds of functionality outcomes that actually need to be recorded.
- Evaluation track convention: see `wiki/agent-evaluation-strategy.md#evaluation-tracks`. Tracks are separate pure evaluation methods; this result-capture work is downstream evaluation infrastructure/promotion, not an evaluation track.

## Related Items

- `PHASE-004` (phase parent)
