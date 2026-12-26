---
id: "SCOPE-027"
title: "SCOPE-ANALYSIS: ScopeMux effectiveness on software-analysis/Qwen from deployed telemetry"
priority: "P1"
type: "research"
area: "SCOPE"
spec: "wiki/agent-evaluation-strategy.md"
status: "qa"
created: "2026-12-24"
updated: "2026-12-24"
attention: "Owner review of the pre-fix baseline; feeds EVAL-011 and the FUTURE-PROOFING-017 keep/expand/retire decision"
---

# SCOPE-ANALYSIS: ScopeMux effectiveness on software-analysis/Qwen from deployed telemetry

## Evaluation record

```text
Track: telemetry measurement (not an evaluation track)
Subbranch: none
Goal: product-improvement
Rubric: ScopeMux purpose (wiki/workspace-intelligence.md) + FUTURE-PROOFING-017 decision criteria
Project: software-analysis (analysis/operations repo)
Agent models: qwen4-35b-a3b-unc-iq2xs (ollama; matrillobase1 via oizg-rem-034, Jasper via its local launcher) / not stratified
Owner: opencode-modded-rust / SCOPE board
```

## Question

With ORT performance telemetry now deployed, can we evaluate ScopeMux's
effectiveness and improvements, and is ScopeMux providing benefit to the
smaller-context use case it was built for, in the `software-analysis` repo on
matrillobase1 and Jasper using Qwen?

## Answer

**Yes for the operational questions; no for the formal keep/expand/retire
decision.** The deployed telemetry is sufficient to measure activation,
provider/fallback, freshness, latency, injected tokens, and raw candidate
counts. On this workload it shows that ScopeMux is **active and reliable but not
providing a measurable benefit**: the injected context is dominated by one
stale, unrelated file repeated many times, the model does not read those
candidates, and the model sometimes has to dismiss the hit as unrelated.

This is a **negative/neutral early signal**, not a final verdict. The sample is
small (13 unique retrieval turns), the repo is prose/analysis-heavy and therefore
a poor fit for a code map, and there is no controlled generic-vs-WIP task pack.
The evidence supports **keep experimental, do not expand, fix quality first**,
not retirement.

## Data and method

- Pre-fix baseline captured 2026-12-24.
- matrillobase1: `/home/matrillo/repos/software-analysis`, Qwen
  `qwen4-35b-a3b-unc-iq2xs` via `ollama` base URL
  `http://oizg-rem-034:8089/v1`.
- Jasper: `/home/moctezuma/apps/software-analysis`, same Qwen model via its
  `ort-qwen4` launcher.
- Perf source: `~/.local/share/opencode/perf/samples.jsonl` on each host.
- Transcript/session source: `~/.local/share/opencode-ort/opencode.db` on each
  host (read-only).
- Dedupe: by `(session_id, created_at)` because the emitter writes some turns
  twice with only best-effort GPU fields differing (`BUG-142`). Without this,
  matrillobase1's 18 retrieval rows become 9 unique turns.
- Archive check: `standards-session-archive perf query` on CaveHouse. The
  archive currently has **no `retrieval_*` fields**; `STD-246` is still open, so
  only local JSONL + transcript metadata are usable for retrieval evaluation.
- Retrieval profile in all cases: `qwen-ollama-experiment`, representation
  `search`, budget 400.

## What the telemetry shows (deduplicated)

| | matrillobase1 | Jasper |
|---|---|---|
| Unique Qwen turns in repo | 30 (20 sessions) | 7 (4 sessions) |
| Retrieval-bearing turns | 9 (8 sessions) | 4 (3 sessions) |
| Providers | 8 `scopemux`, 1 `generic` fallback | 4 `scopemux` |
| Freshness | `fresh` on all `scopemux` turns | `fresh` on all |
| Injected tokens (budget 400) | p50 349, max 381 | p50 347, max 398 |
| Candidate count (raw) | p50 14, max 18 | p50 13, max 20 |
| Retrieval latency | p50 **4.72 s**, p95 6.02 s | p50 **0.16 s**, p95 0.57 s |
| Turn outcomes (retrieval) | 5 completed, 1 error, 1 aborted, 2 running | 2 completed, 1 error, 1 running |
| Builds | 0.1.25 / 0.1.27 | 0.1.26 / 0.1.27 |

Availability is not the problem: the profile fires, the map is fresh, and the
fallback path works (1 of 9 matrillobase1 turns fell back to `generic` with
`provider_unavailable` after the 5 s timeout). matrillobase1's 4-6 s retrieval
latency is consistent with a cold/lazy map build; Jasper is sub-second.

## Retrieval quality evidence (the important part)

Candidate content, not just counts, is the failure:

- Candidate lists were dominated by **one stale file repeated 14 times** —
  usually `analysis/TGT-0005/scripts/inventory_dotnet.py` or
  `disassemble_parties.py`.
- One Jasper list had **50 entries, 45 of them empty strings**; other lists
  mixed duplicates and empties.
- Across all **10 candidate-bearing retrieval sessions** (7 matrillobase1, 3
  Jasper), **zero distinct candidate paths were subsequently read by the
  model**.
- The actual injected reminder was three blocks from the same stale file, each
  carrying the same `[matched: ...]` list. The matched terms included
  `if`, `not`, `read`, `get`, `per`, `re`, `yet`, and numeric fragments such as
  `12`, `200`, `60`.
- The model noticed the noise in `ses_bb6799...`: "Next, let's look at the
  TGT-0005 analysis (the ScopeMux hit points to
  analysis/TGT-0005/scripts/inventory_dotnet.py)…", then recovered with
  "TGT-0005 is Bannerlord (a game), and the ScopeMux hit is unrelated."

Session-level tool use gives no exploration-saving signal:

- matrillobase1 retrieval sessions: 49 `read` calls across 8 sessions (6.1 per
  session), 2 `grep` calls.
- matrillobase1 pre-profile/non-retrieval sessions: 81 `read` calls across 12
  sessions (6.75 per session), 10 `grep` calls.
- Jasper retrieval sessions: 17 `read` calls across 3 sessions; the one
  non-retrieval session: 2 `read` calls.
- These are different tasks and not a controlled A/B; they only show that
  there is no visible reduction in exploration.

## What this means for the smaller-context purpose

The purpose is to return the smallest faithful slice so a small local model or
subagent does not have to explore/read files. On this data:

- The injected slice is only ~350 tokens against 25k-208k input contexts; the
  possible token saving must come from avoided exploration, and no avoidance is
  visible.
- The pulled candidates were not the files the model read; they were stale
  files from another target.
- The model had to reason around the injected hit, so the net effect is noise,
  not assistance.
- The repo is prose/analysis-heavy; markdown is intentionally not parsed as
  code, so the code map has little relevant material. The Qwen model is also
  configured with a 262k context, so this workload does not test a genuinely
  context-starved model or subagent.

**Conclusion: no measured benefit on this workload, and a qualitative negative
on relevance.** Part of that is a workspace/task-class mismatch, which is itself
an activation-policy finding: code-map ScopeMux should not auto-activate on
prose/analysis repos or on tasks whose relevant artifacts are boards/handoffs.

## What the telemetry still cannot answer

`FUTURE-PROOFING-017` requires:

- 20 real tasks and 10 subagent tasks;
- the same model/task run with the generic provider and the WIP provider;
- input/output tokens and cost per successful task;
- context precision/recall against a hand-checked relevant set;
- task success and verification/review outcome;
- p50/p95 retrieval and turn latency;
- map freshness at request time;
- fallback rate/reason;
- subagent token savings;
- held-out and out-of-distribution tasks.

The current data has 13 unique retrieval turns, turn-level
`completed/aborted/error` only, no task-success/verification join, no tool-call
counts in perf samples, no controlled generic arm, and no subagent tasks. The
archive cannot fill the gap until `STD-246` ingests the retrieval fields.

## Data-quality caveats

- **Near-duplicate turn emission** (`BUG-142`): matrillobase1 39 extra rows out
  of 439; Jasper 19 out of 370. The pairs differ only in GPU fields, so
  full-JSON dedupe misses them.
- **Endpoint locality** (`BUG-142`): matrillobase1's `ollama` endpoint is remote
  (`oizg-rem-034:8089`) but samples say `endpoint_kind=local`; that is
  provider-class, not host locality.
- **Archive gap**: no retrieval dimensions on `perf query` until `STD-246`.
- **Candidate counts** overstate distinct candidates because of duplicates and
  empties (`BUG-141`).

## Verdict

- **Keep experimental; do not expand.** The early signal is negative/neutral on
  the repo where ScopeMux has been used.
- **Do not retire on 13 turns.** The sample is too small and the workspace is a
  poor code-map fit; retirement would be premature.
- **Fix before re-evaluating.** Display visibility first (`BUG-140`), then
  dedupe (`BUG-141`), relevance/activation (`SCOPE-028`), telemetry integrity
  (`BUG-142`), and measurement joins (`SCOPE-029`). Then run the delayed
  re-evaluation (`EVAL-011`) with the same repo, model, prompt/task set, and
  review process.

## Delayed re-evaluation

`EVAL-011` is the revisit card, placed in `hold` until further notice. It will
re-run this same study after the fixes and several weeks of `software-analysis`
/ Qwen usage, using this card as the pre-fix baseline, and then feed the formal
`FUTURE-PROOFING-017` decision.

## Artifacts and evidence locations

- matrillobase1 perf: `~/.local/share/opencode/perf/samples.jsonl`
- Jasper perf: `~/.local/share/opencode/perf/samples.jsonl`
- matrillobase1 ORT DB: `~/.local/share/opencode-ort/opencode.db`
- Jasper ORT DB: `~/.local/share/opencode-ort/opencode.db`
- Archive read check: CaveHouse `~/standards/session-archive/bin/standards-session-archive perf query`
- Evidence sessions (matrillobase1): `ses_4df429c47470444b964229b67a6e6c8e`,
  `ses_a16d617a9545476c8f09f209c70388b2`,
  `ses_bb6799fbed604e6fbed3ccc1b6ba3267`,
  `ses_c0aa948ee5cb448cbb6f38c34d65e735`,
  `ses_9ec5004a4886454b88f8899e102c4680`,
  `ses_bf5bff87e1c149808701ece11f88d36c`,
  `ses_b38eca76079c4a5ab9c6fff4eda8cd30`
- Evidence sessions (Jasper): `ses_e260bf32bc1e41eb9ca682fdd0a85eed`,
  `ses_4b6cb5d640da49e5b96fc5ca7ba0a062`,
  `ses_e5602a2809c64ca8b210deb8425b099d`

## Related

- `FUTURE-PROOFING-017` — formal keep/expand/retire criteria
- `SCOPE-020` — live-usage/owner-QA gate (quality evidence)
- `SCOPE-021` / `SCOPE-022` — pre-drive scan and keyword-pull quality gates
- `SCOPE-023` / `SCOPE-024` / `SCOPE-025` / `SCOPE-026` — telemetry and query
  surface
- `BUG-140` — chat display visibility gate
- `BUG-141` — duplicate/empty candidates
- `SCOPE-028` — relevance gate, stopword matching, task-class activation
- `BUG-142` — telemetry integrity
- `SCOPE-029` — candidate-quality, tool-use, task-outcome joins
- `EVAL-011` — delayed re-evaluation
- `STD-246` — archive retrieval-field ingest (external)
- `H-036` — handoff sequencing
