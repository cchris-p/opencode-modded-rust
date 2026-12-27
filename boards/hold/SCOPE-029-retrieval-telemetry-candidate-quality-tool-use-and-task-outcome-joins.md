---
id: "SCOPE-029"
title: "Extend retrieval telemetry with candidate-quality, tool-use, and task-outcome joins for the ScopeMux keep/expand/retire decision"
priority: "P1"
type: "feature"
area: "SCOPE"
spec: "wiki/agent-evaluation-strategy.md"
status: "hold"
created: "2026-12-24"
updated: "2026-12-24"
attention: "Blocked by BUG-140 display gate; promote and implement only after the chat display lands"
---

# Extend retrieval telemetry with candidate-quality, tool-use, and task-outcome joins for the ScopeMux keep/expand/retire decision

## Summary

The deployed telemetry can now show activation, provider/fallback, freshness,
latency, injected tokens, and raw candidate counts. It still cannot answer the
questions that `FUTURE-PROOFING-017` requires: were the pulled candidates
relevant, did the model actually use them instead of exploring, and did the task
succeed? Add the missing per-turn fields and join keys so the delayed
re-evaluation (`EVAL-011`) can compare the same repo/model/prompt/review process
before and after the fixes.

This card extends the existing `PerfSample` contract and transcript metadata; it
does not create a new telemetry system or change retrieval behavior. The full
data-flywheel/outcome contract remains `SCOPE-008`; this card records the
minimum joins needed for the ScopeMux decision.

## Why this exists

The 2026-12-24 `software-analysis` analysis had to infer relevance by manually
joining transcript reads to candidate paths, and had to infer exploration by
counting `read`/`grep` parts in the session database. It also could not use
"task success" because the perf `outcome` field is only
`completed`/`aborted`/`error` for the turn, not the task/board outcome.

Without these fields, the next evaluation will repeat the same manual work and
will still be unable to satisfy `FUTURE-PROOFING-017`'s 20-task / 10-subagent
review criteria.

## Scope

### 1. Candidate-quality fields

Add additive fields (no schema-version bump unless required) to the `turn`
sample and/or transcript metadata:

- `retrieval_candidate_unique_count` — distinct non-empty paths/blocks after
  dedupe (`BUG-141`).
- `retrieval_candidate_duplicate_count` — collapsed duplicates.
- `retrieval_candidate_empty_count` — dropped empty/non-path entries.
- `retrieval_gate_result` — `injected` | `suppressed_no_matches` |
  `suppressed_weak` | `fallback_<reason>` when `SCOPE-028` adds the gate.
- `retrieval_candidate_used_count` — number of distinct pulled paths that the
  turn read or cited (computed after the turn, from tool calls/transcript
  parts).
- Keep candidate paths on transcript metadata only; do not add prompt/response
  text or absolute candidate paths to perf samples.

### 2. Tool-use fields

Record per turn (counts only):

- `tool_read_count`, `tool_grep_count`, `tool_glob_count`, `tool_total_count`.
- Optionally `files_read_count` and `files_read_non_candidate_count` to measure
  avoided exploration without storing paths in perf samples.
- These can be emitted from the existing tool-call path; they must not require
  reading transcripts from the perf writer.

### 3. Task-outcome join

- Record a stable task/board correlation key when the session is operating on a
  known card/target (`task_id`/board id; never free text).
- Add a minimal `task_outcome` field with a small vocabulary
  (`success` | `partial` | `failed` | `unknown`) recorded by the runtime/task
  layer when it is known, not guessed from the turn outcome.
- Keep the full outcome/training contract in `SCOPE-008`; this card only makes
  the join possible for ScopeMux evaluation.
- Do not fabricate success from `finish_reason` or from the absence of an
  error.

### 4. Archive and query surface

- Open/link the standards follow-up (`STD-246`) to ingest and expose the new
  fields on the archive perf query.
- Add the new fields to the local `debug perf` summary/filters (`SCOPE-026`).
- Document the fields and the no-text constraint in
  `wiki/agent-evaluation-strategy.md` and `wiki/workspace-intelligence.md`.

## Execution policy (owner, 2026-12-24)

- Implement in a dedicated temporary worktree; one card = one branch = one PR
  targeting `development`.
- Merge the PR to `development` after local verification; QA runs on the merged
  `development` build.
- After merge, leave this card in `qa` (not `done`) for later owner testing.
- Remove the worktree and merged branch before finishing; never merge to `main`.

## Non-goals

- Implementing the full data flywheel or a governed training export
  (`SCOPE-008`).
- Storing prompt/response text, candidate paths in perf samples, or secrets.
- Changing retrieval behavior, ranking, activation, or budgets.
- Building a dashboard or alerting system.
- The 20-task/10-subagent task pack itself (`FUTURE-PROOFING-017` /
  `EVAL-011`).

## Acceptance criteria

- [ ] A scoped turn records unique/duplicate/empty candidate counts consistent
      with the deduplicated injection.
- [ ] A scoped turn records whether the gate injected or suppressed, with the
      suppression reason.
- [ ] A scoped turn records read/grep/glob and total tool-call counts.
- [ ] A scoped turn records how many distinct pulled candidates were read or
      cited, when the turn completes.
- [ ] A known task/board id and a truthful `task_outcome` can be joined to the
      turn; unknown is explicit, never inferred.
- [ ] The fields are additive, backward-compatible, and contain no text or
      candidate paths in the perf sample.
- [ ] `debug perf` exposes the fields; the standards follow-up is linked for
      archive ingest/query.
- [ ] Tests cover serialization, no-text invariants, deduped counts, used-count
      computation, and unknown outcome.
- [ ] Docs updated.

## Verification

- Unit tests in `opencode-util` (sample serialization), `opencode-session`
  (turn/read accounting), and the CLI perf surface.
- Live Qwen turn on `software-analysis`: the sample shows the deduped candidate
  counts, tool counts, and whether any pulled path was read.
- A no-outcome turn shows `task_outcome=unknown`, not `success`.
- `debug perf --json` includes the new fields; archive query check after
  `STD-246` lands.

## Related

- `BUG-140` — display gate
- `BUG-141` — dedupe/empty candidate prerequisite
- `SCOPE-028` — relevance gate and activation policy
- `BUG-142` — trustworthy one-sample-per-turn and endpoint tags
- `SCOPE-008` — full retrieval provenance/outcome data contract
- `SCOPE-023` / `SCOPE-024` / `SCOPE-025` — retrieval telemetry and metadata
- `SCOPE-026` — local perf query surface
- `SCOPE-027` — analysis that required manual joins
- `FUTURE-PROOFING-017` — formal keep/expand/retire criteria
- `EVAL-011` — delayed re-evaluation
- `STD-246` — archive ingest/query (external)
- `H-036` — handoff sequencing
