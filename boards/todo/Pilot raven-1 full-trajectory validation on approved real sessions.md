---
id: "EVAL-007"
title: "Pilot: raven-1 full-trajectory validation on approved real sessions"
priority: "P2"
type: "research"
area: "EVAL"
spec: "wiki/agent-evaluation-strategy.md"
status: "todo"
created: "2026-12-22"
---

# Pilot: raven-1 full-trajectory validation on approved real sessions

Parent: `EVAL-001`.

## Summary

Run the raven-1 `full-trajectory-validation` subbranch on a small,
explicitly-approved set of real sessions with full tool call/result payloads to
validate tool-level questions (`tool_error`, `loop_or_stuck`, etc.) and
compare raven-1 outputs against known outcomes.

## Scope

- Use approved sessions (small bounded sample, e.g. 3-5) exported through
  `EVAL-003` with redaction/egress gate (`INFRA-155`) clearance.
- Goal: `product-improvement` only; strictly separate from fine-tuning.
- Apply rubric v2 (`EVAL-004`) and helper v2 (`EVAL-006`); pure raven-1
  generation only — no ORT steps inside generation.
- Compare `tool_error`/`loop_or_stuck`/completion signals against transcript/
  board/commit/QA evidence; record precision/false-positive notes and known
  limitations.
- Record results in the raven-1 catalog (`EVAL-005`) with metadata header and
  no raw transcript/secret content.

## Acceptance criteria

- Full-trajectory input with tool payloads + model/harness metadata is confirmed.
- `tool_error`/`loop_or_stuck` results compared to ground truth; keep/revise/
  drop recommendation recorded.
- Egress approval/redaction documented; only bounded summary/report committed.
- Catalog entry created.

## Non-goals

- ORT sessions track runs or scaffolding.
- Fine-tuning/training/promotion decisions.
- Sending unapproved session content to a hosted judge.

## Related

- `EVAL-001`, `EVAL-002`, `EVAL-003`, `EVAL-004`, `EVAL-005`, `EVAL-006`, `EVAL-010`
- standards `INFRA-155` — session-evaluation redaction/egress gate
- `RESEARCH-011` — archive breadth baseline
