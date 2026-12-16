---
id: "SCOPE-020"
title: "ScopeMux live-usage and owner-QA gate"
priority: "P1"
type: "chore"
area: "SCOPE"
spec: "wiki/workspace-intelligence.md"
status: "todo"
created: "2026-12-06"
attention: "Owner-only gate: live ScopeMux usage + explicit owner QA sign-off; also blocks all DECISION-* implementation until passed"
---

# ScopeMux live-usage and owner-QA gate

## Summary

Final acceptance gate for ScopeMux (the Workspace Intelligence Protocol provider).
ScopeMux is optional and evidence-only, so it must be proven in **real daily use**
and signed off by the owner before the decision layer builds on it.

This card **blocks all `DECISION-*` implementation**. It is also the upstream
dependency for `DECISION-019` (DECISION-CONFIRMATION).

## Rule (owner, 2026-12-06)

- While this card is open, no `DECISION-*` implementation starts.
- If this story **passes**, **all ScopeMux cards move to `done`** (the open set
  listed below), and `DECISION-019` unblocks.
- Passing this card does **not** close `DECISION-*` cards or generic
  `FUTURE-PROOFING-*` cards; those have their own gates.

## Why this exists

ScopeMux is the first real consumer of the Workspace Intelligence Protocol and
sits under the decision layer. Building the decision substrate before ScopeMux is
validated live would stack unproven assumptions. This gate converts "it is
implemented and unit-tested" into "it actually helps in the daily driver".

## Scope

- Owner runs ORT as the real daily driver for a meaningful window with the
  ScopeMux / workspace-intelligence capability profile active.
- Deterministic checks green: `scripts/qa/ort-qa.sh all` plus any ScopeMux
  self-QA (`scopemux-self-qa` skill).
- Quality/latency/cost acceptable vs the generic provider; no wedges, no
  regressions, no orphaned servers.

## Pass criteria

- [ ] Live daily-driver usage recorded (window, sessions, what it helped).
- [ ] `scripts/qa/ort-qa.sh all` green on the shipped artifact.
- [ ] No regression: sessions do not wedge/hang; retrieval quality acceptable;
      latency/cost acceptable.
- [ ] Owner explicit sign-off recorded on this card.

## On pass (cascade)

Move each open ScopeMux-scoped card to `done` (record the pass + date on each):

- `SCOPE-007` - Subagent-scoped workspace intelligence and per-subagent budgets
- `SCOPE-008` - Feed retrieval provenance and map outcomes into the data flywheel
- `SCOPE-011` - Add out-of-process Workspace Intelligence Protocol transport
- `SCOPE-015` - Persistent workspace map foundation
- `FUTURE-PROOFING-014` - Define the WIP contract and capability negotiation
- `FUTURE-PROOFING-015` - Replace hardcoded Qwen-only ScopeMux activation with capability-profile policy
- `FUTURE-PROOFING-016` - Package the native workspace-intelligence provider as an artifact
- `FUTURE-PROOFING-017` - Measure ScopeMux against generic retrieval; keep-expand-retire criteria

Out of scope for the cascade (do not auto-close): `DECISION-*`,
`FUTURE-PROOFING-001`/`013` program epics, and any card that merely mentions
`scopemux` for build steps (e.g. `BUG-*`/`INFRA-*`).

## Dependencies

- Blocks: all `DECISION-*` implementation; `DECISION-019` (DECISION-CONFIRMATION).
- Blocked by: nothing (this is the root gate).

## Verification

- Record the QA command output and the live-usage evidence on this card.
- On pass, the cascade moves are explicit `bd` actions with this card as the
  reference; no other disposition changes.

## Related

- `SCOPE-005`, `SCOPE-019`, `SCOPE-018` (done ScopeMux foundations)
- `FUTURE-PROOFING-013` (Workspace Intelligence Protocol program)
- `DECISION-019` (DECISION-CONFIRMATION)
- `wiki/workspace-intelligence.md`, `invariants/workspace-intelligence.md`

## Work note — 2026-12-16 (wrap-up before OIZG handoff)

- H-032 (BUG-111 + BUG-112) stopped before implementation; no QA pass yet, so
  this card stays in `todo` and remains owner-gated.
- BUG-111 (non-blocking map build + `vendor` exclusion) and BUG-112 (native
  core log flood + untracked-memory warning + bounded server stderr) still block
  a clean ScopeMux pass. Investigation findings and next steps are recorded on
  both cards and in `handoffs/H-032-scopemux-map-build-stall-handoff.md`.
