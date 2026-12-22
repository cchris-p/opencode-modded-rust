---
name: raven-1-evaluation
description: Run the raven-1 evaluation track — thorough evaluation using pure raven-1 trajectory generation with subbranches for breadth review, full-trajectory validation, rubric calibration, and failure mining. Use when asked to evaluate with raven-1, expand the raven-1 pilot, calibrate raven-1 rubrics, or mine failure labels. Never insert ORT steps inside raven-1 result generation.
license: MIT
compatibility: opencode
metadata:
  audience: maintainers
  workflow: evaluation-track
---

# raven-1 Evaluation Track

Follow `~/standards/docs/evaluation-conventions.md` and
`wiki/agent-evaluation-strategy.md#evaluation-tracks` before starting.

This track is **thorough trajectory evaluation using pure raven-1 result
generation**. It is a pure evaluation method and is kept strictly separate from
the ORT sessions track (ad hoc / surgical evaluation of 3-5 real sessions).

**Non-negotiable:** no ORT step (or any other track's steps) may be inserted in
the middle of raven-1 result generation. ORT may evaluate raven-1 results only
downstream after generation completes.

## Required record header

```text
Track: raven-1
Subbranch: breadth-session-review | full-trajectory-validation | rubric-calibration | failure-mining
Goal: product-improvement | fine-tuning
Rubric: <question pack name/version>
Project: <repo/domain>
Agent models: <models> | mixed / not stratified
Owner: <repo>/<board/card>
Model: langchain/raven-1
Endpoint: OpenRouter Decisions API
```

Every run has exactly one goal. Never mix or pool product-improvement and
fine-tuning findings, rubrics, ground truth, or consensus. For a
`fine-tuning` goal, coordinate with
`agent-benchmarks/.opencode/skills/fine-tuning-goal-evaluation/SKILL.md` while
keeping raven-1 generation pure and separate.

## Subbranches

- **`breadth-session-review`** — many real sessions, archive-redacted text and
  reasoning, cheap advisory/failure-mining signals. Existing helper:
  `scripts/raven-1-pilot.py`. Known limitation: the session archive strips tool
  payloads (`text: null`), so `tool_error`/loop questions are invalid here.
- **`full-trajectory-validation`** — pull full tool call/result payloads from the
  source `opencode.db` or live ORT endpoint, redact secrets, rerun a revised
  rubric, and validate tool-error/loop questions. Still pure raven-1 generation.
- **`rubric-calibration`** — build a labeled gold subset from known outcomes and
  measure raven-1 precision/recall, evidence validity, and calibration per
  project and agent model. Require evidence for actionable answers. Drop or
  rewrite questions with no discrimination (e.g. `context_helped`,
  `agent_recovered` in the original pilot; `tool_error` on archive input).
- **`failure-mining`** — use raven-1 findings as weak labels/failure leads only;
  never treat raw judge scores as training ground truth or promotion labels.
  Route findings per goal: product-improvement to ORT/ScopeMux cards;
  fine-tuning to `agent-benchmarks` / `model-training` as a separate output.

## Execution workflow

1. **Declare metadata and goal first.** Confirm the subbranch and rubric; stop
   if `track`/`goal`/`rubric`/`project`/`agent_model`/owner are missing.
2. **Prepare the trajectory input.** Fetch the session(s), convert to an
   accepted raven-1 format (LangSmith trajectory or OpenAI/Anthropic format),
   and record provenance. Do not add ORT findings or other track judgments to the
   state. Redact secrets; never commit raw transcripts or content-bearing
   results.
3. **Design questions.** Use 1-10 keyed questions per request (`noul`, `choice`,
   or `score`), each within the 500-token limit including instructions/criteria.
   Require evidence; treat evidence-less high-confidence answers as untrusted.
4. **Run pure raven-1 generation.** Use `python3 scripts/raven-1-pilot.py` (or
   the equivalent API call) against `langchain/raven-1` on the OpenRouter
   Decisions API. Record model version, usage/cost, errors, and raw answers in
   a private temp/ignored location.
5. **Validate and analyze.** Check that evidence sources resolve to valid
   message/block offsets and quoted text. Summarize findings separately by goal;
   do not pool across goals or methods.
6. **Write outputs to the owning destination.**
   - `product-improvement`: ORT/ScopeMux findings cards/docs.
   - `fine-tuning`: separate evaluation-report/card in `agent-benchmarks`
     (and linked `model-training` card where trainer work is involved).

## Limits and safety

- Free window ends 2027-01-01 00:00 UTC; the key used in the pilot showed 50
  free-model requests/day (20 req/min), 5M context. Check current limits.
- Data handling: LangChain says US inference, ZDR, no training on submitted
  data; OpenRouter forwards trajectory content to LangChain. Privacy/egress
  approval and secret masking are required before sending private sessions.
- Known pilot caveats: archive input lacks tool payloads; `tool_error` was
  invalid on archive input; `loop_or_stuck` undercalled a user-reported stuck
  session; `context_helped` did not discriminate. Use an evidence-required
  rubric and calibration before relying on a score.
- Do not auto-fail or auto-close runs from raven-1 output; treat it as advisory
  unless a calibrated promotion gate explicitly says otherwise.

## References

- `~/standards/docs/evaluation-conventions.md`
- `wiki/agent-evaluation-strategy.md#evaluation-tracks`
- `docs/research/RESEARCH-011-raven-1-trajectory-evaluation.md`
- `scripts/raven-1-pilot.py`
