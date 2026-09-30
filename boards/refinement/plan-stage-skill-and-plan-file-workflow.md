---
id: "FEAT-067"
title: "Strengthen the plan stage and plan-file workflow"
priority: "P2"
type: "feature"
area: "FEAT"
spec: "wiki/indydevdan-videos.md"
status: "refinement"
created: "2026-09-30"
---

# Strengthen the plan stage and plan-file workflow

## Summary

Decide whether the V1 plan stage should gain a dedicated, reusable plan skill / plan-file
workflow modeled on the external "/Plan skill" research, or stay as-is.

## Why this exists

Plan mode and the plan file already have parity gates and outages (`GATE-003`, `BUG-023`) plus a
skills-parity card (`SKILLS-002`), but no card treats the plan stage itself as a repeatable
workflow artifact. The external research indexed in `wiki/indydevdan-videos.md` rebuilds the
plan skill as a reusable planning process.

## Scope

- Review how the plan stage and plan file currently behave and where they stall.
- Evaluate adopting a reusable plan skill/workflow for the V1 plan stage.
- Keep the runtime authoritative for task state; the plan is an artifact, not a lifecycle owner.
- No runtime change lands under this card.

## Done when

- A decision exists on a plan skill/workflow: adopt, defer, or reject.
- If adopted, follow-up cards define the skill contract and its relationship to the plan file.
- The decision is recorded in repo-local docs.

## Related items

- `GATE-003` Gate: plan mode and the plan file must match vanilla OpenCode exactly
- `BUG-023` Root-cause plan-mode session stall after tool calls without results
- `SKILLS-002` Plan URL-backed skills parity

## Notes

- Reference `invariants/plan-mode.md` when deciding scope.
