---
id: "RESEARCH-011"
title: "Evaluate LangChain raven-1 trajectory evaluation for improving ScopeMux and ORT"
priority: "P2"
type: "research"
area: "RESEARCH"
spec: "https://www.tiktok.com/t/ZPFmQfGX9/"
status: "todo"
created: "2026-12-21"
---

# Evaluate LangChain raven-1 trajectory evaluation for improving ScopeMux and ORT

## Summary

Research whether LangChain **raven-1** — a trajectory model that evaluates full
agent trajectories (messages and tool calls) and returns evidence spans — can
be used to improve **ScopeMux** and **ORT**.

This is a research/evaluation card only; no implementation or adoption is
requested yet. A null result ("not useful or not worth integrating") is valid.

## Evaluation track placement

- **Locked track:** raven-1 evaluation track.
- **Subbranch:** breadth real-session review (this pilot).
- **Goal:** `product-improvement` (ScopeMux/ORT) — strictly this goal only; no fine-tuning
  labels or pooled cross-goal findings from this pilot.
- **Not** part of the separate **ORT sessions** evaluation track (ad hoc / surgical,
  e.g. 3-5 sessions).
- Pure raven-1 result generation: no ORT step is inserted in the middle of raven-1
  generation. ORT may evaluate raven-1 results downstream.
- Cross-repo policy: `~/standards/docs/evaluation-conventions.md`.
- Repo-side convention: `wiki/agent-evaluation-strategy.md#evaluation-tracks`.

## Source / summary card

- **Standards summary card:** `NEWS-022` in `~/standards`
  (`boards/todo/Tech news - LangChain raven-1 agent-trajectory evaluator (@estop845 TikTok 7720760591131987231).md`)
- **Short link (this request):** <https://www.tiktok.com/t/ZPFmQfGX9/>
- **Resolved video:** <https://www.tiktok.com/@estop845/video/7720760591131987231>

What the video and summary card describe:

- LangChain **raven-1 Trajectory Model** evaluates agent trajectories in
  production: whether the agent recovered from a tool failure, got stuck in a
  loop, or frustrated the user.
- Vendor claims 90% of Claude Opus 5.5's eval accuracy at roughly 1/450th the
  cost, with evidence spans pointing at the exact messages/tool calls behind an
  answer.
- Two-stage design: a small projection model selects relevant trajectory chunks,
  then a fine-tuned Qwen3.6-35B-A3B decision model answers eval questions and
  returns evidence spans over trajectories up to ~5M tokens.
- Available via LangSmith, OpenRouter, and the System One API as
  `langchain/raven-1`; free in LangSmith Online Evaluators until 2026-12-31.
- Served through the **System One API**, adjacent to the fleet's Jev/Laya
  decision-engine work (`STD-089`).

## Why this might matter to ScopeMux and ORT

- **ORT harness evaluation:** cheap trajectory scoring could feed the agent
  evaluation strategy, failure classification gates, review triage, and
  regression checks on ORT sessions (loop detection, tool-failure recovery,
  user-frustration signals).
- **ScopeMux:** trajectory evidence spans could help judge whether retrieval /
  workspace-context behavior helped or harmed a run, and localize failures to
  specific messages or tool calls.
- **Cost profile:** per-run evaluation at ~$0.00075/request could make
  continuous or sampled evaluation practical, versus frontier-model judging.
- **Local model family:** the decision model is Qwen3.6-35B-A3B-derived,
  related to the fleet's local Qwen3.6/4 35B MoE models on `jasper` and
  `oizg-rem-034`.

## Research findings (2026-12-21)

### Access and API

- **OpenRouter Decisions API works** with the existing fleet
  `OPENROUTER_API_KEY`: `POST https://openrouter.ai/api/v1/decisions` with
  `model: "langchain/raven-1"`. A smoke call returned
  `model: "langchain/raven-1-20261208"`, structured answers with evidence
  spans, and `cost: 0`.
- **Free through 2027-01-01 00:00 UTC** on both OpenRouter and the LangSmith
  LLM Gateway (and LangSmith Online Evaluators free until 2026-12-31).
  - OpenRouter route needs no LangSmith account.
  - LangSmith route requires beta org access, an org admin enabling raven-1, and
    the US gateway (`https://gateway.smith.langchain.com/v1/systemone`) with
    `LANGSMITH_API_KEY` + `LANGSMITH_WORKSPACE_ID`; not currently configured.
  - OpenRouter free tier: 20 requests/min; this key shows 50 free-model
    requests/day (1,000/day if the account has bought >= $10 credits).
- **Request shape:** `state` (trajectory) + `questions` (1-10 keyed questions).
  Question types: `noul` (yes/no probability), `choice` (2-16 options),
  `score` (2-16 levels). At most 500 tokens/question including instructions and
  criteria. Trajectory formats: LangSmith trajectory, OpenAI Chat Completions,
  OpenAI Responses, Anthropic Messages, ATIF. Context limit shown as 5M tokens.
- **Response:** `answers.<id>` with probability/choice/score, confidence, and
  `evidence[]` (`text`, `score`, `sources` paths + Unicode offsets). Evidence
  span accuracy on LangChain's benchmark was 74.8%.
- **Data handling / privacy:** LangChain runs inference in the US on Modal;
  raven-1 is zero data retention (content processed in memory, not logged or
  stored) and LangChain says submitted data is not used for training. Sending
  through OpenRouter forwards the trajectory content to LangChain's provider;
  sensitive content must be excluded/masked before sending.

### Watchdog session corpus

- The centralized session archive (`standards-session-archive remote ...`) is
  reachable from this machine and reports **4,962 active sessions**:
  **4,388 vanilla (`opencode`)** and **574 ORT**.
  - Largest harness/system pools: `oizg-rem-034` vanilla 1,019, ORT 153;
    `j8rsxy` ORT 131; `matrillobase1` ORT 117; `jasper` ORT 75; `webapps` ORT
    37.
  - `watchdog-dev` repo has ORT sessions across `oizg-rem-034`, `webapps`,
    `matrillobase1`, including runner sessions such as `ses_caf99db...` and
    `ses_973485e...`.
- **Archive fidelity limitation:** archive `show` transcripts include message
  roles and part types (`text`, `reasoning`, `toolCall`, `toolResult`,
  `tool`, `step-start`, `step-finish`), but tool parts are indexed with
  `text: null` and no tool name/input/output payload. Full tool-call
  trajectories exist only in source `opencode.db` stores or live session
  endpoints, not in the archive index.
- An archive session example (`ses_ef9987478fe04de7b1f949c88df9a6ba`, ORT,
  `oizg-rem-034`, `watchdog-dev`) has 46 messages / ~40 KB JSON, with
  reasoning and toolCall/toolResult parts.

## Pilot results (2026-12-21)

Full research/pilot report:
`docs/research/RESEARCH-011-raven-1-trajectory-evaluation.md`.

- Pilot ran on **19 recent `watchdog-dev` ORT sessions** from the archive with 9 typed questions
  per session via OpenRouter Decisions API (`langchain/raven-1`), archive-redacted
  text/reasoning only; 1,108,420 input tokens, **$0** (free window).
- **Promising:** `task_completed` matched coarse transcript labels 19/19; `user_frustrated`
  aligned with explicit profanity/abortion/correction cases; `concrete_result` mostly matched;
  203/203 evidence sources resolved to valid message/block offsets.
- **Unreliable as phrased:** `tool_error` is invalid without tool payloads (14/19 >=0.8, 10
  without evidence); `loop_or_stuck` undercalled a user-reported stuck session; `context_helped`
  did not discriminate (all 19 >=0.89, 11 without evidence); `agent_recovered` gave vacuous highs.
- **Recommendation:** advisory post-run QA signal only, pending a second pilot with full
  trajectories (tool call/result payloads), a tightened rubric, and an explicit privacy/egress
  approval. ScopeMux value remains unproven and needs a targeted on/off A/B.
- Helper script: `scripts/raven-1-pilot.py`.

## Key questions

1. Does raven-1's eval signal actually identify real ORT failures (tool loops,
   bad retries, compaction errors, retrieval mistakes) better than existing
   heuristics or local checks?
2. Can it be integrated without sending private trajectories to a hosted
   service, or is a local/open-weight equivalent (or the System One API shape)
   required?
3. Are the vendor claims (90% of Opus 5.5 accuracy at ~450x lower cost,
   evidence-span accuracy) reproducible on ORT trajectories?
4. What is the cheapest viable pilot: evaluate a sample of existing session
   trajectories and compare its findings against human/board QA?
5. Does the value accrue mainly to ORT harness evaluation, ScopeMux retrieval
   evaluation, or both?

## Acceptance criteria

- A short evidence-backed assessment of raven-1 (claims vs. docs/report,
  privacy/egress constraints, cost, availability) in this repo's wiki or docs.
- A bounded pilot on existing ORT/ScopeMux trajectories (sample size and
  method stated up front), with results compared against existing checks or
  human judgment.
- A clear keep/expand/retire recommendation: adopt for a named evaluation
  surface, run a larger experiment, or reject with reasons.
- No private trajectories leave the machine unless explicitly approved.

## Non-goals

- Adopting raven-1 as a runtime dependency during this card.
- Replacing the Jev/Laya decision layer or the existing decision-log design.
- Sending fleet session transcripts to a hosted evaluator without explicit
  approval.

## Related

- Standards `NEWS-022` — LangChain raven-1 agent-trajectory evaluator summary
  card.
- Standards `STD-089` — Jev/Laya decision-engine umbrella.
- `RESEARCH-009` — regularized recursive self-improvement loop for ORT.
- `RESEARCH-010` — RuneBench harness evaluation.
- `FUTURE-PROOFING-017` — ScopeMux keep/expand/retire measurement.
- `EVAL-001` — raven-1 evaluation track program (scaffolding, templates, catalog, pilots)
- `EVAL-007` — pilot: raven-1 full-trajectory validation on approved real sessions
- `docs/research/RESEARCH-011-raven-1-trajectory-evaluation.md`
- `wiki/agent-evaluation-strategy.md` (`#evaluation-tracks`)
- `wiki/workspace-intelligence.md`
