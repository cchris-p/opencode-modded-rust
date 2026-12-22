---
id: "EVAL-001"
title: "raven-1 evaluation track program: scaffolding, templates, results catalog, and pilots"
priority: "P1"
type: "epic"
area: "EVAL"
spec: "wiki/agent-evaluation-strategy.md"
status: "todo"
created: "2026-12-22"
---

# raven-1 evaluation track program: scaffolding, templates, results catalog, and pilots

## Summary

Operationalize the **raven-1 evaluation track** for the **product-improvement**
goal: thorough, pure raven-1 result generation with scaffolding, run templates,
a results library/catalog, and pilots across different situations. This is
card-only planning right now; implementation follows in the child cards.

The **ORT sessions track** remains ad hoc/surgical evaluation of 3-5 real
sessions. We already understand what those results look like; no ORT-session
test cards or scaffolding are part of this program. Keep the tracks separate and
never insert ORT inside raven-1 result generation.

Cross-repo policy: `~/standards/docs/evaluation-conventions.md`.
Track skills: `.opencode/skills/raven-1-evaluation/` and global
`evaluation-conventions`. Existing pilot/card: `RESEARCH-011`.

## Track identity

- **Track:** raven-1
- **Goal:** `product-improvement` (ScopeMux/ORT); fine-tuning-goal work is
  separate downstream promotion-side evaluation (`agent-benchmarks` `FINETUNE-003`)
- **Subbranches:** breadth-session-review, full-trajectory-validation,
  rubric-calibration, failure-mining
- **Pure generation rule:** raven-1 produces its own results untouched; ORT may
  evaluate raven-1 outputs only downstream, never inside generation.

## Children

- `EVAL-002` — raven-1 evaluation run-record schema, metadata template, and strict validator
- `EVAL-003` — raven-1 full-trajectory exporter and model/harness metadata capture
- `EVAL-004` — raven-1 rubric v2 and calibration gold set
- `EVAL-005` — raven-1 evaluation results library/catalog
- `EVAL-006` — raven-1 pilot helper v2 and subbranch run templates
- `EVAL-007` — Pilot: raven-1 full-trajectory validation on approved real sessions
- `EVAL-008` — Pilot: raven-1 general vs project-scoped review (aa-studies vs watchdog-dev)
- `EVAL-009` — Pilot: raven-1 harness and agent-model stratification
- `EVAL-010` — Pilot: raven-1 rubric calibration against the gold set

## Non-goals

- ORT sessions track scaffolding, test cards, or runs (ad hoc only; results are
  already understood).
- Fine-tuning/training execution, benchmark promotion, or ORT product changes
  inside this evaluation program.
- Mixing or pooling product-improvement and fine-tuning findings.
- Inserting ORT or another track inside raven-1 result generation.

## Next Agent Instructions

**Current state:** Evaluation conventions, global/ORT/fine-tuning skills, the
`RESEARCH-011` pilot, and the raven-1 scaffolding/pilot cards are committed and
pushed; no child implementation has started. ORT sessions stays ad hoc-only and
gets no scaffolding or test cards.

**Start here:** read `~/standards/docs/evaluation-conventions.md`,
`wiki/agent-evaluation-strategy.md#evaluation-tracks`,
`.opencode/skills/raven-1-evaluation/SKILL.md`, then pick up `EVAL-002` through
`EVAL-006`; run pilots `EVAL-007` through `EVAL-010` after foundations.

**Verify:** `bd --check-duplicates`; cards stay in `todo` until implemented/QA'd.

**Known issues:** the session archive strips tool payloads (`text: null`) and
model metadata; the raven-1 free window ends 2027-01-01 00:00 UTC; full-tool
payload egress requires standards `INFRA-155` approval first.

**Gates:** product-improvement goal only for ORT `EVAL-*`; fine-tuning goal is
separate in `agent-benchmarks` `FINETUNE-003`; never insert ORT inside raven-1
result generation or pool goals.

**Do not:** scaffold/run ORT sessions track here; commit raw transcripts,
secrets, or content-bearing results; promote cards to `done` without evidence/QA.

## Related

- `RESEARCH-011` — existing raven-1 breadth pilot and report
- `docs/research/RESEARCH-011-raven-1-trajectory-evaluation.md`
- `wiki/agent-evaluation-strategy.md#evaluation-tracks`
- `~/standards/docs/evaluation-conventions.md`
- `~/standards/opencode/skills/evaluation-conventions/SKILL.md`
- `.opencode/skills/raven-1-evaluation/SKILL.md`
- `~/apps/agent-benchmarks` `FINETUNE-003` (fine-tuning goal; separate)
- standards `INFRA-155` (session-evaluation redaction/egress gate)
