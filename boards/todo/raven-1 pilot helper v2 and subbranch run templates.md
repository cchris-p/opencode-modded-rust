---
id: "EVAL-006"
title: "raven-1 pilot helper v2 and subbranch run templates"
priority: "P1"
type: "feature"
area: "EVAL"
spec: "wiki/agent-evaluation-strategy.md"
status: "todo"
created: "2026-12-22"
---

# raven-1 pilot helper v2 and subbranch run templates

Parent: `EVAL-001`.

## Summary

Upgrade `scripts/raven-1-pilot.py` and add runbook templates for the raven-1
track subbranches so raven-1 evaluation runs are repeatable and metadata-
compliant while remaining pure raven-1 result generation.

## Scope

- Helper v2:
  - accept/validate `track`, `subbranch`, `goal`, `rubric` pack, source format
    (archive-redacted vs full-trajectory), and output destination;
  - emit a metadata-compliant run record (`EVAL-002`) and evidence-validated
    results;
  - support rubric packs/questions from a versioned file (`EVAL-004`);
  - preserve raw outputs in a private/temp/ignored path, never commit them;
  - handle API/model/usage/cost/error capture and evidence span validation;
  - keep generation pure: no ORT judgments/evaluations inserted in the state.
- Subbranch templates/runbooks for:
  - `breadth-session-review` (archive-redacted text/reasoning; known limits),
  - `full-trajectory-validation` (full tool payloads from `EVAL-003`),
  - `rubric-calibration` (gold set/`EVAL-004`),
  - `failure-mining` (weak labels only; goal-separated routing).
- Tests/golden fixtures for conversion, metadata, and evidence validation.

## Acceptance criteria

- Helper produces a valid `EVAL-002` record; invalid metadata/goal mixing fails.
- Each subbranch has a committed runbook/template.
- Archive and full-trajectory input modes both convert to raven-1 accepted
  formats; full mode preserves tool payloads.
- Existing `RESEARCH-011` evidence can be replayed/reconstructed without
  committing raw content.

## Non-goals

- Changing the judge/model or building a local inference path.
- Running the pilots themselves (EVAL-007..010).
- Adding ORT sessions track automation.

## Related

- `EVAL-001`, `EVAL-002`, `EVAL-003`, `EVAL-004`, `EVAL-005`
- `.opencode/skills/raven-1-evaluation/SKILL.md`
- `scripts/raven-1-pilot.py`
