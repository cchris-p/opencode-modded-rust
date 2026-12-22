---
id: "EVAL-004"
title: "raven-1 rubric v2 and calibration gold set"
priority: "P1"
type: "research"
area: "EVAL"
spec: "wiki/agent-evaluation-strategy.md"
status: "todo"
created: "2026-12-22"
---

# raven-1 rubric v2 and calibration gold set

Parent: `EVAL-001`.

## Summary

Design the raven-1 rubric v2 for product-improvement evaluation and a small
human/board-adjudicated gold set to calibrate the judge. Fix the questions that
did not work in the `RESEARCH-011` pilot and keep rubric packs strictly
goal-separated.

## Scope

- Product-improvement rubric pack v2 (ScopeMux/ORT):
  - keep/refine the useful signals (`task_completed`, `user_frustrated`,
    `concrete_result`);
  - fix/drop/reword weak questions: `tool_error` invalid on archive input,
    `loop_or_stuck` undercalled a stuck session, `context_helped` did not
    discriminate, `agent_recovered` gave vacuous highs;
  - require evidence for actionable answers; define confidence/evidence rules;
  - keep 1-10 questions per request, each <=500 tokens, typed (`noul`/`choice`/
    `score`) with clear criteria.
- Separate fine-tuning-goal rubric pack placeholder/contract; its rubric must
  not be shared/pooled with product-improvement (implementation of fine-tuning
  eval belongs to `agent-benchmarks` `FINETUNE-003`).
- Small calibration gold set: selected sessions/trajectories with known
  outcomes from transcript/board/commit/QA evidence, labeled by a human or
  fresh-context adjudicator; record label provenance and ambiguity.
- Calibration metrics/protocol: precision/recall/agreement/evidence validity per
  question, project, and agent model; question keep/drop decisions.

## Acceptance criteria

- Rubric v2 documented/versioned with rationale for each question and known
  failure modes from the pilot.
- Gold set labels/provenance recorded without committing raw private content.
- Calibration protocol defines how to judge question quality and when a
  question is usable for advisory flags.
- Product-improvement and fine-tuning rubric packs are explicitly separate.

## Non-goals

- Training/fine-tuning or promotion decisions.
- Using raw raven-1 scores as training ground truth.
- Running the full calibration pilot (that is `EVAL-010`).

## Related

- `EVAL-001`, `EVAL-002`, `EVAL-006`, `EVAL-010`
- `RESEARCH-011` — pilot findings and known question failures
- `.opencode/skills/raven-1-evaluation/SKILL.md`
- `~/apps/agent-benchmarks` `FINETUNE-003` (separate goal)
