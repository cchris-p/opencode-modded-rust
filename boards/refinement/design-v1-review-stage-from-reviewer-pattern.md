---
id: "START-033"
title: "Design the V1 review stage from the reviewer-agent research"
priority: "P2"
type: "feature"
area: "START"
spec: "wiki/indydevdan-videos.md"
status: "refinement"
created: "2026-09-30"
---

# Design the V1 review stage from the reviewer-agent research

## Summary

Turn the "agent that reviews like you" pattern into a concrete V1 fresh-context review-stage
design, building on the existing verification/review work.

## Why this exists

`invariants/verification.md` requires review in fresh context, and `START-017` enforces the
stage, but the repo has no repeatable definition of what a good review actually does.
`START-022` defines a rubric and fixtures but is blocked pending real transcripts and sessions.
The reviewer-pattern talk indexed in `wiki/indydevdan-videos.md` supplies a concrete process for
shaping reviewer behavior and outputs.

## Scope

- Define reviewer behavior and output shape (blocking vs non-blocking findings, misses, noise)
  grounded in the talk.
- Align with and avoid duplicating `START-022`: this card covers the stage/process, not the
  rubric artifact itself.
- Identify what the reviewer receives and returns as a bounded review result.
- No runtime change lands under this card.

## Done when

- A reviewer-stage design exists that names inputs, outputs, and failure modes.
- The design maps to `invariants/verification.md` and feeds `START-022`.
- Follow-up execution cards are specific if implementation is chosen.

## Related items

- `START-022` Define review quality rubric and fixtures
- `START-017` Enforce verification and review stages in runtime

## Notes

- Review remains a runtime-owned stage; the reviewer is not the final authority.
