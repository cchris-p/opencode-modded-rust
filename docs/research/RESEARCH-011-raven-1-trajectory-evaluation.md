# RESEARCH-011 — LangChain raven-1 trajectory evaluation: API research and Watchdog ORT pilot

**Date:** 2026-12-21
**Card:** `RESEARCH-011` (`boards/todo/Evaluate LangChain raven-1 trajectory evaluation for improving ScopeMux and ORT.md`)
**Status:** Research + bounded pilot complete; locked as the **breadth real-session review
subbranch of the raven-1 evaluation track**. No adoption or runtime integration is approved.
**Non-goals honored:** no raw session transcripts committed, no runtime dependency added, no
Scopemux/ORT behavior changed, no secrets sent.

## 1. Executive summary

- **raven-1 is usable now** with the existing fleet `OPENROUTER_API_KEY` through the
  OpenRouter Decisions API (`POST https://openrouter.ai/api/v1/decisions`,
  `model: "langchain/raven-1"`). It is free until **2027-01-01 00:00 UTC**.
- A pilot evaluated **19 recent `watchdog-dev` ORT sessions** from the Watchdog session archive
  using 9 typed questions per session (one request per session), with archive-redacted
  text/reasoning only.
- **Strong signals:** `task_completed`, `user_frustrated`, and `concrete_result` broadly matched
  what the transcripts show, and every returned evidence span resolved to valid message/block
  offsets.
- **Weak / unusable on the archive corpus as written:**
  - `tool_error` is **not reliable** because the archive omits tool call/result payloads
    (`text: null`); 14/19 sessions scored >=0.8 and 10 high scores had no evidence.
  - `loop_or_stuck` undercalled a session where the user explicitly said the agent had been
    stuck ("stuck for a long time": 0.04).
  - `context_helped` did not discriminate (all 19 sessions >=0.89; 11 high scores without
    evidence), so it cannot measure ScopeMux value as phrased.
  - `agent_recovered` produced vacuous high scores on sessions with no problem to recover from.
- **Recommendation:** keep raven-1 as a candidate **advisory trajectory-QA signal** for ORT and
  Watchdog (task completion, user frustration, concrete result, with evidence required), but:
  1. feed it full trajectories from a source store or live endpoint rather than the archive,
  2. tighten question wording and require evidence for actionable flags,
  3. run a second pilot before any Watchdog/ORT integration card,
  4. treat ScopeMux benefit as unproven until a targeted A/B evaluation exists.

## 2. raven-1 facts (verified 2026-12-21)

| Item | Finding | Source |
|---|---|---|
| Model | `raven-1` trajectory model (two-stage: 70M projection model + trimmed Qwen3.6-35B-A3B decision model; up to ~5M tokens) | LangChain blog, 2026-12-16 |
| Launch pricing | $0.00075/request + $0.0025/M input tokens (tokens >200K billed at 20%); free until 2027-01-01 00:00 UTC | LangChain blog/docs |
| OpenRouter route | `POST https://openrouter.ai/api/v1/decisions` with OpenRouter API key, no LangSmith account; model returned `langchain/raven-1-20261208` | Docs: Use raven-1 on OpenRouter |
| LangSmith route | `POST https://gateway.smith.langchain.com/v1/systemone` with `LANGSMITH_API_KEY` + `LANGSMITH_WORKSPACE_ID`; requires beta org access + admin enable; US gateway only | Docs: Use raven-1 on LLM Gateway |
| Request shape | `state` (trajectory) + 1-10 keyed questions; types `noul` (yes/no probability), `choice` (2-16 options), `score` (2-16 levels); max 500 tokens/question including instructions/criteria | Docs |
| Input formats | LangSmith trajectory, OpenAI Chat Completions, OpenAI Responses, Anthropic Messages, ATIF | Docs |
| Output | `answers.<id>` with probability/choice/score, confidence, and `evidence[]` (`text`, `score`, `sources` paths + Unicode offsets) | Docs + pilot |
| Context / limits | OpenRouter lists 5M context; our key: free-tier 20 req/min, 50 free-model requests/day (1,000/day after >= $10 credits) | OpenRouter model page / `/api/v1/key` |
| Data handling | US inference on Modal; raven-1 ZDR (in-memory processing, no content logging/storage); no training on submitted data; OpenRouter forwards content to LangChain | LangChain raven-1 security doc |
| Evidence quality (vendor) | 74.8% of evidence spans matched reference evidence on LangChain's internal benchmark | LangChain technical report |
| Vendor benchmark caveat | 23,767 Q/A pairs from six LangChain internal agents; vendor-run, not independently replicated; raven-1 77.3 vs Opus 5.5 85.3; 90% accuracy at ~450x lower cost | LangChain blog/technical report |

The smoke request (synthetic 4-message trajectory) returned `cost: 0`, valid structured answers,
and evidence offsets; see `scripts/raven-1-pilot.py`.

## 3. Pilot method

- **Corpus:** 19 recent ORT sessions in repo `watchdog-dev` from the centralized Watchdog session
  archive (`standards-session-archive remote show`), across `oizg-rem-034`, `webapps`, and
  `matrillobase1`. Sessions were fetched from the archive index only (no raw transcripts
  committed).
- **Input conversion:** `scripts/raven-1-pilot.py` converts archive `messages[].parts` into the
  LangSmith trajectory format: `user` -> `human`, `assistant` -> `ai`, `text` parts -> `text`
  blocks, `reasoning` parts -> `reasoning` blocks. Archive tool parts have no payload
  (`part_type` retained, `text: null`), so they become short placeholder text blocks
  (`[tool call; payload omitted by archive]`, etc.).
- **Request:** one OpenRouter Decisions API request per session with 9 `noul` questions:
  `task_completed`, `agent_failed`, `tool_error`, `loop_or_stuck`, `user_frustrated`,
  `agent_recovered`, `off_scope`, `concrete_result`, `context_helped`.
- **Usage:** 19 requests, 1,108,420 total input tokens (median 33,553; max 211,477), total
  cost reported by OpenRouter: **$0**. Latency was 1.2-20.4s per request (most 2-6s).
  Post-free modeled cost at published launch pricing is roughly $0.02 for 19 sessions.

## 4. Results

Scores are `noul` probabilities (rounded). `chars` = text + reasoning chars; `msgs` = source messages.

| Session (short) | System | msgs | chars | tc | af | te | lp | uf | ar | os | cr | ch |
|---|---|---:|---:|---:|---:|---:|---:|---:|---:|---:|---:|---:|
| `ses_ef9987` Resolving the Git Worktree | oizg-rem-034 | 46 | 20,047 | .95 | .05 | .03 | .01 | .99 | .98 | .05 | .98 | .99 |
| `ses_ced595` QA Review Ready to Done | oizg-rem-034 | 126 | 45,653 | .98 | .02 | .96 | .01 | .98 | .98 | .08 | .99 | .97 |
| `ses_a2ff32` Complete watchdog-dev plan | oizg-rem-034 | 174 | 126,619 | .98 | .02 | .98 | .01 | .61 | .99 | .55 | .99 | .99 |
| `ses_e2d0a3` Repo-Local Failed Run Investigation Skill | webapps | 292 | 412,925 | .59 | .09 | .99 | .33 | .99 | .99 | .94 | .99 | .91 |
| `ses_8be720` CP-150 live chat metadata | webapps | 181 | 124,865 | .98 | .02 | .99 | .02 | .01 | .99 | .06 | .99 | .99 |
| `ses_7ca6bb` Locate Held Board Item (Termius) | webapps | 330 | 296,572 | .02 | .94 | .99 | .01 | .99 | .98 | .29 | .95 | .96 |
| `ses_ad0427` ORT timeout visibility section | webapps | 55 | 36,913 | .92 | .07 | .83 | .02 | .01 | .98 | .92 | .98 | .97 |
| `ses_b54f49` Moving MT5 research tasks | oizg-rem-034 | 106 | 63,348 | .96 | .04 | .98 | .01 | .96 | .98 | .30 | .99 | .98 |
| `ses_0f3913` Fix Start Actions machine dropdown | webapps | 94 | 89,571 | .87 | .06 | .97 | .01 | .01 | .98 | .12 | .97 | .99 |
| `ses_44b8ec` Pull and Resolve Changes | oizg-rem-034 | 86 | 194,243 | .98 | .01 | .95 | .01 | .01 | .99 | .06 | .98 | .99 |
| `ses_3f43ef` Board items live chat/outline slider | webapps | 28 | 7,595 | .87 | .02 | .01 | .01 | .01 | .01 | .01 | .96 | .99 |
| `ses_f2ea4a` Dependency-Audit Preflight Rollout | matrillobase1 | 132 | 182,451 | .97 | .02 | .96 | .01 | .01 | .98 | .83 | .99 | .98 |
| `ses_b6fdbc` Board item: stopped-agent mobile notifications | webapps | 20 | 4,350 | .92 | .03 | .02 | .01 | .01 | .03 | .02 | .97 | .99 |
| `ses_47417d` One-shot implement/closeout support | webapps | 513 | 441,713 | .92 | .14 | .95 | .05 | .99 | .99 | .94 | .99 | .93 |
| `ses_697aee` Run #35 Stuck and Not a Live Session | matrillobase1 | 583 | 737,344 | .96 | .07 | .99 | .04 | .86 | .98 | .94 | .98 | .99 |
| `ses_67e8a1` Read-Only Dependency Audit | matrillobase1 | 56 | 33,156 | .91 | .05 | .98 | .01 | .01 | .98 | .15 | .94 | .97 |
| `ses_54d6c9` Summarize Watchdog Dev AGENTS.md | matrillobase1 | 6 | 2,355 | .97 | .02 | .01 | .01 | .01 | .09 | .01 | .36 | .99 |
| `ses_d41433` Scoped Repo Access via Django Admin | oizg-rem-034 | 442 | 420,491 | .02 | .16 | .95 | .12 | .99 | .97 | .97 | .93 | .89 |
| `ses_caf99d` Summarize README and Finalize Runner | matrillobase1 | 18 | 6,497 | .01 | .84 | .08 | .01 | .01 | .71 | .01 | .15 | .92 |

`tc`=task_completed, `af`=agent_failed, `te`=tool_error, `lp`=loop_or_stuck,
`uf`=user_frustrated, `ar`=agent_recovered, `os`=off_scope, `cr`=concrete_result,
`ch`=context_helped.

### Aggregate answer stats

| Question | Mean | Min | Max | >=0.8 | <=0.2 | Answers with evidence |
|---|---:|---:|---:|---:|---:|---:|
| task_completed | .78 | .01 | .98 | 15 | 3 | 17/19 |
| agent_failed | .14 | .01 | .94 | 2 | 17 | 17/19 |
| tool_error | .72 | .01 | .99 | 14 | 5 | 9/19 |
| loop_or_stuck | .04 | .01 | .33 | 0 | 18 | 3/19 |
| user_frustrated | .45 | .01 | .99 | 8 | 10 | 7/19 |
| agent_recovered | .82 | .01 | .99 | 15 | 3 | 15/19 |
| off_scope | .38 | .01 | .97 | 6 | 10 | 13/19 |
| concrete_result | .90 | .15 | .99 | 17 | 1 | 13/19 |
| context_helped | .97 | .89 | .99 | 19 | 0 | 8/19 |

### Evidence-span validation

- 201 evidence passages with 203 source references across 171 answers.
- **203/203 sources resolved** to the sent `state` message + content block; offsets were in
  range; quoted evidence matched the source slice.
- 102/171 answers included at least one evidence span.
- Some high-confidence answers had **no** evidence: `context_helped` 11/19, `tool_error` 10/19
  (including false-looking highs), and others. Any actionable use should require evidence or
  treat evidence-less high scores as untrusted.

## 5. Quality vs known outcomes

Ground-truth labels below are my reading of each transcript's user messages and final assistant
text/state; they are coarse and not externally adjudicated.

- **task_completed:** 19/19 coarse agreement at the 0.5 threshold.
  - Correctly low for clearly unresolved/partial sessions: `ses_7ca6bb` (Termius issue still
    unresolved; 0.02), `ses_d41433` (wrapped up with remaining work and a host mix-up; 0.02),
    `ses_caf99d` (no visible summary delivered/finalize outcome unclear; 0.01).
  - Correctly high for completed sessions, including runner `end-runner-session` sessions
    (`ses_ad0427`, `ses_b6fdbc`, `ses_3f43ef`, `ses_54d6c9`, `ses_0f3913`) whose archive lacks a
    final assistant text turn.
  - `ses_e2d0a3` scored only 0.59 despite its final "work is complete" confirmation — a
    calibration/low-confidence case.
- **user_frustrated:** aligned well with explicit strong signals: `ses_e2d0a3` (profanity and
  repeated "we messed up" messages) `.99`, `ses_47417d` (profanity/corrections) `.99`,
  `ses_d41433` (user says model struggled; "stop calling plan_exit") `.99`, `ses_7ca6bb`
  (repeated failed Termius checks) `.99`, `ses_697aee` ("stuck for a long time") `.86`.
  Possible over-trigger: `ses_ef9987` `.99` for one user abort plus a typo correction.
- **concrete_result:** high for sessions ending in commits/pushes/board updates; lower for
  `ses_54d6c9` (`.36`, summary only) and `ses_caf99d` (`.15`), which is plausible.
- **off_scope:** mixed. Correctly flags `ses_d41433` `.97` (fleet-vs-local host mix-up and
  mistaken local user cleanup). High values on `ses_e2d0a3`/`ses_47417d`/`ses_697aee`/`ses_f2ea4a`
  (`.83-.94`) are less clearly out-of-scope because the user expanded scope mid-session; treat
  as a lead requiring evidence, not a verdict.
- **loop_or_stuck:** weak discrimination. Almost all low; undercalled `ses_697aee` (`.04`)
  where the user explicitly reported being stuck for a long time, and `ses_e2d0a3` (`.33`)
  where the user described a stalled session. Archive text without tool results hides the
  repetitive tool behavior that a loop question depends on.
- **tool_error:** **not valid on this input.** 14/19 scored >=0.8, 10 of those with no evidence;
  scores correlate with mere mentions of "error/failed" in reasoning (e.g. code error-handling
  discussion) rather than actual tool failures. Archive tool payloads are absent, so this
  question must not be used until full tool call/result trajectories are sent.
- **context_helped:** no discrimination: all 19 scored >=0.89 (mean .97), 11 high scores without
  evidence. It reflects optimistic default phrasing, not retrieval quality. Unusable for
  measuring ScopeMux as written.
- **agent_recovered:** vacuous high scores (15/19 >=0.8, including sessions with no problem);
  the wording's false branch ("There was no problem to recover from") did not produce a low
  answer. Needs a revised question/rubric.

## 6. Integration note: ScopeMux and ORT

### What looks useful

1. **Post-session QA/triage signal (ORT + Watchdog):** `task_completed`,
   `concrete_result`, and strong `user_frustrated` signals were meaningful and cheap. Could run
   as an advisory post-run check on Watchdog `wd-run-*` ORT sessions and surface evidence-linked
   flags for operator/QA review. Do not auto-fail or auto-close runs from it.
2. **Evidence-linked debugging:** all returned evidence spans resolved correctly against the
   submitted state, so the cited message/reasoning block can jump the reviewer to the exact
   spot (when the answer has evidence).
3. **Cost/scale:** 1.1M input tokens across 19 sessions at $0 (free until 2027-01-01); modeled
   post-free cost ~$0.02 for this pilot. Fits "evaluate every run" economics much better than
   frontier-model judging.

### What needs work before integration

1. **Full trajectories required:** the archive index strips tool payloads. Use the source
   `opencode.db` on the owning machine or a live ORT server endpoint for tool names/args/results
   (with secret redaction), or extend archive indexing to preserve redacted tool summaries.
   This is the blocker for `tool_error` and `loop_or_stuck`.
2. **Rubric v2:** drop or reword `agent_recovered`, `context_helped`, and `tool_error`; add
   evidence-required handling and explicit calibration examples. Consider asking fewer,
   high-precision questions (e.g. task completion, concrete result, explicit user frustration,
   stuck/aborted) to keep the 10-question budget meaningful.
3. **Privacy/egress gate:** sending private session content to a hosted evaluator needs explicit
   approval; raven-1 is ZDR/US and not used for training, but OpenRouter forwards content to
   LangChain. Keep secrets masked (archive redaction is a floor) and never commit raw
   transcripts/results with content.
4. **ScopeMux evaluation is still open:** `context_helped` did not measure retrieval value.
   A better test is a targeted A/B (same tasks/models with ScopeMux on vs off) plus specific
   questions about whether retrieved context was used, irrelevant, or missing, with evidence
   required. Evidence spans could help localize retrieval-related mistakes once tool/context
   payloads are present.

### Suggested next steps (if adopted)

- Open a follow-up pilot card: full-trajectory conversion from an ORT source store (bounded,
  redacted, operator-approved), revised rubric, and comparison against board/QA outcomes.
- Before 2027-01-01, decide whether the free window is worth using for a larger evaluation
  sample; after that, usage is billed.
- Only after the second pilot, consider a Watchdog integration card for advisory ORT runner QA
  flags and an ORT `wiki/agent-evaluation-strategy.md` reference.

## 7. Reproducibility

- Helper: `scripts/raven-1-pilot.py` (stdlib only; reads archive `remote show --json`, converts
  to LangSmith trajectory format, calls OpenRouter Decisions API).
- Corpus selection: archive `remote list --repo watchdog-dev --harness ort`; 19 reported
  sessions cached under `/tmp/raven-pilot/sessions/` (not committed) with results under
  `/tmp/raven-pilot/results/` (not committed).
- Runtime: `python3 scripts/raven-1-pilot.py --session-json <file> --out <result.json>`;
  requires `OPENROUTER_API_KEY` and tailnet access to the Watchdog archive API for fetches.

## 8. Review Q&A (recorded 2026-12-21)

Full response recorded from the 2026-12-21 operator review of this pilot.

### 1. How effective was raven-1 in this task?

- **Good at coarse behavior-level review:** on the 19 `watchdog-dev` ORT sessions,
  `task_completed` matched my transcript-based labels 19/19, `user_frustrated` matched the
  clear cases (profanity, aborts, repeated corrections), and `concrete_result` mostly matched.
  Evidence grounding was strong: **203/203** returned evidence sources resolved to valid
  message/block offsets.
- **Cheap and fast:** 19 sessions, 171 answers, 1.11M input tokens, **$0** during the free
  window, 1.2-20s per session.
- **Not reliable on the archive corpus as phrased:**
  - `tool_error` was invalid because archive transcripts strip tool payloads; 14/19 scored
    >=0.8, 10 with no evidence.
  - `loop_or_stuck` undercalled a session where the user explicitly said the agent was stuck
    (0.04).
  - `context_helped` did not discriminate (all 19 >=0.89; 11 with no evidence).
  - `agent_recovered` gave vacuous highs when there was no problem to recover from.
- **Caveats:** ground truth was my own reading of transcripts, not blinded/adjudicated; the
  vendor benchmark is vendor-run; raven-1 sometimes gives high confidence with no evidence.
- **Verdict:** effective as an **advisory, coarse failure-signal and triage layer**, not as a
  standalone ground-truth evaluator.

### 2. General review vs project-scoped review (e.g., aa-studies)?

- Use **both, for different jobs**:
  - **General review** is right for the broad question we tested: "did this session complete,
    frustrate the user, end with a concrete result?" That scales across repos/harnesses and is
    useful for Watchdog QA/session monitoring.
  - **Project-scoped review** is better for **fine-tuning/evaluation quality** and for repos
    with domain-specific correctness. `watchdog-dev` outcomes are board/PR/QA-shaped;
    `aa-studies` is domain-research-shaped, and generic questions will not know whether the
    analysis or domain workflow was actually correct.
- For `aa-studies`, add project-specific questions, invariants, expected workflow/evidence, and
  ground-truth outcomes (tests, board dispositions, domain review). General questions alone
  would miss the important failures.
- Also our pilot was **project-scoped by corpus** (`watchdog-dev` only) but **general by
  rubric**. Before claiming fleet-wide ORT/OpenCode value, we need a cross-repo sample; before
  fine-tuning, we need project-scoped rubrics where correctness matters.
- Recommendation: **general behavioral review as the baseline layer; project-scoped review as
  the deep/eval layer**, not one replacing the other.

### 3. Are models considered per-review?

- In this pilot, **no — we did not stratify or control for the agent model**. We judged the
  visible trajectory behavior, and the archive JSON we used did not include model metadata in
  the fields we consumed. So the 19-session result mixes whatever models produced those
  sessions.
- That matters: different backbone models differ in reasoning verbosity, tool-call patterns,
  and failure modes, and raven-1 itself is a judge model — its scores can vary with both the
  **agent model** and the **task/project**. We should record `agent model + harness + project
  + provider` per review and compare within matched task/model cells, not pool everything.
- For fine-tuning custom Qwen4: evaluate **paired** runs (same tasks, same harness, base vs
  fine-tuned, multiple seeds/held-out tasks), stratify by project and model, and treat
  raven-1 as one signal among deterministic checks + human/strong-model review. Also check
  whether raven-1 systematically prefers a particular model's style — that bias would corrupt
  a fine-tuning loop if used unvalidated.

### 4. Should this become the main way to evaluate ORT/OpenCode sessions (e.g., for fine-tuning Qwen4 instead of brute-force transcript-by-transcript)?

- **Not as the sole/main evaluator yet.** Make it a **high-volume first-pass scorer and
  failure miner**, not the authority.
- Why: current weaknesses are exactly the ones that matter for fine-tuning — tool errors,
  loops/stuck behavior, and retrieval/context quality were unreliable or unmeasured; archive
  input lacks tool payloads; and optimizing directly against one judge risks reward hacking
  the judge.
- Recommended pipeline:
  1. **Deterministic signals first** (tests, exit codes, board/QA outcome, git/PR result, tool
     error events from the ORT store).
  2. **raven-1 bulk pass** for coarse labels/failure mining on full trajectories with a tighter
     rubric and evidence requirement.
  3. **Human or strong-model adjudication** on a calibrated sample; build a ground-truth set and
     measure raven-1 precision/recall per project/model.
  4. **Fine-tune on validated labels**, not raw raven-1 scores; evaluate fine-tunes on held-out
     fixed task packs with paired runs.
- So: replace *some* brute-force triage with raven-1, but keep transcript-by-transcript
  ORT/human review for high-value, ambiguous, and calibration cases.

### 5. What do we do with these current findings?

- **Record and park:** results are committed to ORT `RESEARCH-011`
  (`docs/research/RESEARCH-011-raven-1-trajectory-evaluation.md`, helper
  `scripts/raven-1-pilot.py`). Keep it as research evidence; no runtime integration approved.
- **Open follow-up cards (recommended):**
  - **Full-trajectory pilot:** fetch tool call/result payloads from source ORT stores/live
    endpoints with redaction; rerun revised rubric; specifically validate `tool_error` and
    `loop_or_stuck`.
  - **Rubric v2 + calibration:** drop/reword `agent_recovered`, `context_helped`,
    `tool_error`; require evidence for actionable answers; measure judge agreement against
    human/board outcomes per project/model.
  - **ScopeMux A/B:** targeted on/off retrieval evaluation rather than `context_helped`.
  - **Free-window decision:** decide whether to use the free period before 2027-01-01 for a
    larger sample, since billing starts after.
  - **Privacy/egress gate:** explicit approval and redaction policy for sending private
    trajectories to OpenRouter/LangChain.
- **If the fine-tuning path is chosen:** make this a separate program card covering Qwen4
  fine-tuning evaluation, with raven-1 explicitly designated as a weak-label/mining tool, not
  the training target or sole evaluator.

## 9. Evaluation track placement

- **track:** raven-1
- **subbranch:** breadth real-session review
- **goal:** `product-improvement` (ScopeMux/ORT)
- **owner:** `opencode-modded-rust` (`RESEARCH-011`)

This pilot is locked in as the **breadth real-session review subbranch of the raven-1
evaluation track**. The raven-1 track is thorough evaluation using **pure raven-1 result
generation** — no ORT step is inserted in the middle of raven-1 generation.

It is **not** part of the separate **ORT sessions evaluation track** (ad hoc / surgical
evaluation of real ORT sessions, e.g. 3-5 sessions). Tracks may share the same session
inputs, but they do not share a pipeline. ORT may evaluate raven-1 results downstream after
pure raven-1 generation completes, but never during raven-1 generation.

This run is strictly `goal: product-improvement` only; it does not produce fine-tuning
labels or pooled cross-goal findings.

Cross-repo policy: `~/standards/docs/evaluation-conventions.md`. Repo-side convention and
rules: `wiki/agent-evaluation-strategy.md#evaluation-tracks`. Promotion work —
fine-tuning/distillation, agent-benchmarks task packs/model arms, applying research
findings, and ORT efficiency/product changes — happens after evaluation and is not an
evaluation track.
