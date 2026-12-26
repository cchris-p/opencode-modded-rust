---
id: "SCOPE-028"
title: "Add a relevance gate and stopword-aware matching, and stop auto-activating code-map retrieval on prose/task-mismatched workspaces"
priority: "P1"
type: "feature"
area: "SCOPE"
spec: "wiki/workspace-intelligence.md"
status: "hold"
created: "2026-12-24"
updated: "2026-12-24"
attention: "Blocked by BUG-140 display gate; promote and implement only after the chat display lands"
---

# Add a relevance gate and stopword-aware matching, and stop auto-activating code-map retrieval on prose/task-mismatched workspaces

## Summary

ScopeMux currently activates for `ollama/qwen*` in every workspace whose config
does not override the profile. In the `software-analysis` repository, which is
an analysis/operations repo dominated by markdown, boards, handoffs, and prose,
the code map repeatedly returns a stale Python script from an unrelated target
(TGT-0005) and injects it into TGT-0007/TGT-0008/torrent sessions. The candidate
is "fresh" by map freshness but not relevant to the task, and the model has to
dismiss it. Add a relevance gate so weak/irrelevant results fall back to generic
with no injection, improve term matching, and make activation aware of the
workspace/task class.

This is the quality follow-up to `SCOPE-022` (candidate core-idea keyword pull)
and the quality half of `SCOPE-020` (owner live-usage gate). It does not replace
`SCOPE-022`'s indexing work; it records the observed failure and adds the gate
that prevents a weak result from being injected.

## Evidence (2026-12-24, `software-analysis` + Qwen)

- Matched-term lists in the injected reminder were dominated by stopwords and
  trivial tokens: `if`, `not`, `read`, `get`, `per`, `re`, `yet`, plus numeric
  fragments such as `12`, `200`, `60`.
- The same stale file
  `analysis/TGT-0005/scripts/inventory_dotnet.py` (or
  `disassemble_parties.py`) was returned across TGT-0007, TGT-0008, SynthV, and
  torrent sessions.
- Across 10 candidate-bearing retrieval sessions (7 matrillobase1, 3 Jasper),
  **zero distinct candidate paths were subsequently read by the model**.
- In `ses_bb6799...` the model reasoned "the ScopeMux hit points to
  analysis/TGT-0005/scripts/inventory_dotnet.py", then recovered with "TGT-0005
  is Bannerlord (a game), and the ScopeMux hit is unrelated."
- The repo is prose/analysis-heavy; markdown is intentionally not parsed as
  code, so the code map has little relevant material to return. The configured
  Qwen model also has a 262k context, so this workload is not context-starved;
  the failure is relevance/activation, not budget pressure.

## Scope

### 1. Relevance gate (runtime-owned)

- After dedupe (`BUG-141`), compute a relevance signal over the surviving
  candidates using the provider's score/confidence and matched-term quality.
- Require a configurable minimum: at least one candidate that passes a minimum
  score, and at least one distinct non-empty path.
- If the gate fails, return/record `no_matches` (or the applicable fallback
  reason) and **inject nothing**. Do not spend the 400-token budget on a weak
  or duplicated hit.
- Keep the runtime authoritative for inclusion; the map remains evidence-only.
- Record the gate decision in retrieval telemetry and transcript metadata so
  "activated but suppressed" is observable.

### 2. Stopword-aware term matching

- Drop stopwords, 1-2 character tokens, pure numbers/numeric fragments, path
  separators, and objective boilerplate before scoring.
- Use field-weighted IDF/BM25-style scoring rather than per-term substring
  matching; cap the number of terms sent and returned.
- Keep exact symbol/anchor lookups as a strong boost; a real symbol hit should
  not be suppressed by the general relevance gate.
- This work is the quality slice of `SCOPE-022`; do not fork a second
  tokenizer/index. Implement in the core/provider path already chosen by that
  card.

### 3. Workspace/task-class activation policy

- Do not auto-activate code-map retrieval on prose/analysis workspaces whose
  task artifacts are markdown, boards, or handoffs. Either:
  - keep ScopeMux off for that workspace/task class, or
  - use a prose/board-appropriate retrieval path and record the representation
    honestly.
- Scope candidates to the active target/board/handoff where available;
  unrelated target directories must not dominate.
- Keep the built-in Qwen profile as the default only where a code map is
  plausibly useful; make the prose/analysis exception explicit in the profile
  policy rather than a hidden model branch.

### 4. Provenance and docs

- Record the gate outcome, suppression reason, unique candidate count, and
  activation class in the existing retrieval telemetry/metadata.
- Update `wiki/workspace-intelligence.md` and
  `wiki/agent-evaluation-strategy.md` with the gate and activation policy.
- Link the observed evidence on `SCOPE-020`, `SCOPE-022`, and `SCOPE-027`.

## Execution policy (owner, 2026-12-24)

- Implement in a dedicated temporary worktree; one card = one branch = one PR
  targeting `development`.
- Merge the PR to `development` after local verification; QA runs on the merged
  `development` build.
- After merge, leave this card in `qa` (not `done`) for later owner testing.
- Remove the worktree and merged branch before finishing; never merge to `main`.

## Non-goals

- Deduplicating/cleaning candidate lists (`BUG-141`).
- Changing the chat display (`BUG-140`).
- Adding a new telemetry system or archive schema (`SCOPE-029`, `STD-246`).
- Semantic/embedding search, LLM summarization, or replacing grep outright.
- Changing the 400-token budget as the primary fix; a smaller irrelevant
  injection is still worse than none.

## Acceptance criteria

- [ ] A Weak/duplicate-only/irrelevant result is suppressed with a recorded
      `no_matches`-class reason and no injection, instead of consuming the
      token budget.
- [ ] A real symbol/anchor hit still wins and is injected.
- [ ] Stopwords, short tokens, numeric fragments, and objective boilerplate are
      excluded from scoring; tests cover the observed `if/not/read/get/per/re`
      and numeric cases.
- [ ] A prose/analysis workspace with no relevant code map does not
      auto-inject the same stale code file; the chosen activation/prose policy
      is recorded.
- [ ] Candidates outside the active target/board/handoff are de-prioritized or
      excluded according to the recorded policy.
- [ ] The gate outcome is visible in telemetry and transcript metadata.
- [ ] Existing fallback behavior and the generic provider remain unchanged.
- [ ] Docs updated; `SCOPE-022` evidence updated.

## Verification

- Unit tests for stopword/token filtering, scoring, gate thresholds, and
  suppression reasons.
- Fixtures from the observed `software-analysis` case: stale TGT-0005 path on a
  TGT-0007/TGT-0008 task must be suppressed or de-prioritized.
- Live Qwen run on `software-analysis`: a task with no relevant code map falls
  back with no injection; a real code task still gets a relevant slice.
- Telemetry check: suppressed cases record a reason and do not report injected
  tokens.

## Related

- `SCOPE-020` — live-usage and owner-QA gate (quality evidence)
- `SCOPE-021` — init-time scan/refresh cadence (latency companion)
- `SCOPE-022` — candidate core-idea keyword pull (index/scoring foundation)
- `SCOPE-023` / `SCOPE-024` — retrieval telemetry dimensions/negative cases
- `SCOPE-025` — transcript provenance
- `SCOPE-026` — local perf query surface
- `SCOPE-027` — analysis that exposed the stale/stopword hits
- `BUG-140` — display gate
- `BUG-141` — dedupe/empty-path prerequisite
- `BUG-142` / `SCOPE-029` — telemetry integrity and measurement joins
- `FUTURE-PROOFING-017` — formal keep/expand/retire decision
- `H-036` — handoff sequencing
