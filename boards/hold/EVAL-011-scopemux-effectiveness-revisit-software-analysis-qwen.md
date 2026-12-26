---
id: "EVAL-011"
title: "Revisit ScopeMux effectiveness on software-analysis/Qwen after fixes and several weeks of usage (same study, prompt, and review)"
priority: "P2"
type: "research"
area: "EVAL"
spec: "wiki/agent-evaluation-strategy.md"
status: "hold"
created: "2026-12-24"
updated: "2026-12-24"
attention: "Hold until further notice: do not start before BUG-140/141/142, SCOPE-028/029 land and several weeks of post-fix usage accrue"
---

# Revisit ScopeMux effectiveness on software-analysis/Qwen after fixes and several weeks of usage (same study, prompt, and review)

## Summary

This is the delayed re-evaluation of ScopeMux after the chat-visibility and
retrieval-quality fixes land and the owner has used the same repo/model for
several more weeks. It repeats the 2026-12-24 study as closely as possible so
the comparison is meaningful: same repository (`software-analysis`), same Qwen
model (`qwen4-35b-a3b-unc-iq2xs` via OIZG), same task/prompt set, same review
process, and the same telemetry/transcript method. The only intended changes are
the fixes and the additional usage.

Do **not** start this card until the owner explicitly releases it from hold.

## Why this exists

The pre-fix baseline (`SCOPE-027`) found ScopeMux active and reliable but
injecting duplicated, stale, largely irrelevant candidates; the model read none
of them and sometimes had to dismiss them. That is enough to stop expansion and
fix quality, but not enough to make the formal `FUTURE-PROOFING-017`
keep/expand/retire decision (small sample, prose-heavy repo, no controlled
generic arm). This card is the controlled follow-up after the fixes.

## Hold conditions

Keep this card in `hold` until **all** of the following are true:

- `BUG-140` (chat display) is merged and verified; the owner can see what
  ScopeMux pulled and whether it was used.
- `BUG-141` (candidate dedupe/empty paths), `SCOPE-028` (relevance gate,
  stopword-aware matching, task-class activation), `BUG-142` (one sample per
  turn, endpoint locality), and `SCOPE-029` (candidate-quality, tool-use,
  task-outcome joins) are merged.
- `SCOPE-021` / `SCOPE-022` quality gates are either passed or explicitly
  dispositioned by the owner.
- At least several weeks of post-fix `software-analysis` / Qwen usage have
  accrued (owner to set the exact window; propose **>= 4 weeks and >= 20 scoped
  real tasks**, whichever is later).
- The archive retrieval fields (`STD-246`) are available, or the owner
  explicitly accepts a local-only re-run.

If any condition is missing, leave the card in `hold` and record why.

## Same-study requirements

Use the same study shape as `SCOPE-027`:

- **Repo:** `software-analysis` on matrillobase1 (and Jasper where the same
  launcher/model applies).
- **Model:** `qwen4-35b-a3b-unc-iq2xs` with the `qwen-ollama-experiment`
  profile; same budget (400) and same endpoint family (OIZG / the same Jasper
  launcher); do not silently switch models or budgets.
- **Prompt/task set:** the same kind of analysis/operations tasks and, where
  possible, the same specific prompts/sessions as the baseline. Record any
  unavoidable differences.
- **Review process:** the same rubric and manual review used in `SCOPE-027`:
  activation, fallback, freshness, injected tokens, distinct candidates,
  duplicate/empty counts, candidate/read overlap, tool-use counts, task
  outcome, latency, and the formal `FUTURE-PROOFING-017` criteria.
- **Data sources:** local `samples.jsonl` + ORT session DB, deduped by
  `(session_id, created_at)`, plus archive query once `STD-246` is live.
- **Comparison:** pre-fix `SCOPE-027` baseline vs post-fix run; do not mix the
  two arms.

## What to measure

Record at minimum:

- activation rate, provider, profile, representation, freshness, fallback
  reason;
- injected tokens vs budget, distinct files/blocks, duplicate/empty counts;
- candidate relevance and read/cited overlap;
- read/grep/glob/tool-call counts per session and per turn;
- task outcome and verification/review outcome (truthful, not inferred from
  `finish_reason`);
- p50/p95 retrieval and turn latency;
- input/output tokens and cost per successful task (local model cost may be
  zero; record the model/host cost basis);
- any subagent-scoped runs and their token savings;
- the keep/expand/retire decision inputs.

## Decision

At the end, record one of the `FUTURE-PROOFING-017` outcomes with evidence:

- **expand** only if there is >= 10% token reduction per successful task or a
  measurable task-success/review-quality improvement, with no task-success
  regression and no worse cost per successful task;
- **keep tiered** if it helps local models/subagents but not frontier models;
- **retire or keep experimental** if there is no measurable benefit after the
  review.

The card is not complete until the decision and rationale are recorded and the
`FUTURE-PROOFING-017` card is updated.

## Non-goals

- Tuning the map to the evaluation set.
- Mixing pre-fix and post-fix results into one score.
- Starting before the visibility/fixes/usage gates are met.
- A public leaderboard.

## Related

- `SCOPE-027` — pre-fix baseline and method
- `FUTURE-PROOFING-017` — formal keep/expand/retire criteria
- `SCOPE-020` — live-usage/owner-QA gate
- `SCOPE-021` / `SCOPE-022` — pre-drive quality gates
- `BUG-140` — chat display visibility gate
- `BUG-141` — candidate dedupe/empty paths
- `SCOPE-028` — relevance gate, stopword matching, task-class activation
- `BUG-142` — telemetry integrity
- `SCOPE-029` — candidate-quality/tool-use/outcome telemetry joins
- `STD-246` — archive retrieval-field ingest (external)
- `H-036` — handoff sequencing
