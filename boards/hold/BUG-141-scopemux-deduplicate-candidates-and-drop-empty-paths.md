---
id: "BUG-141"
title: "Deduplicate ScopeMux candidates and drop empty paths before injection and telemetry"
priority: "P1"
type: "bug"
area: "BUG"
spec: "wiki/workspace-intelligence.md"
status: "hold"
created: "2026-12-24"
updated: "2026-12-24"
attention: "Blocked by BUG-140 display gate; promote and implement only after the chat display lands"
---

# Deduplicate ScopeMux candidates and drop empty paths before injection and telemetry

## Summary

ScopeMux candidate lists contain the same path repeated many times and contain
empty strings. The duplicate entries consume the 400-token injection budget,
make the injected context misleadingly large, and produce a noisy transcript.
The fix is to deduplicate by normalized path/block before budget selection and
before writing message metadata or performance telemetry, and to drop empty or
non-path candidates.

This is a correctness fix at the provider/runtime boundary. It does not change
ranking or relevance; that is `SCOPE-028`.

## Evidence (2026-12-24, `software-analysis` + Qwen)

Local ORT perf and transcript data on matrillobase1 and Jasper:

- Many turns had a candidate list where **the same file appeared 14 times**,
  for example `analysis/TGT-0005/scripts/inventory_dotnet.py` repeated 14/14.
- One Jasper turn had **50 candidate entries, 45 of them empty strings**; other
  lists mixed a repeated path with empty entries.
- Across 10 candidate-bearing retrieval sessions, raw lists had 10-50 entries
  but only **1-5 distinct non-empty paths**; the actual injected reminder
  contained three blocks from the same file.
- The `retrieval_candidate_count` telemetry therefore overstates the number of
  distinct candidates, and `retrieval_injected_tokens` spends budget on
  repeated content.
- The model in `ses_bb6799...` explicitly had to dismiss the repeated
  TGT-0005 hit as unrelated to the current task.

## Scope

- Deduplicate candidates by normalized path plus block/symbol identity
  (`block_id` when present) before applying the token budget and before
  injecting the reminder.
- Drop candidates with empty/whitespace paths, `file://`-only paths, or other
  non-file placeholders.
- Preserve the existing ranking order: keep the first/best occurrence and
  collapse later duplicates; do not reorder distinct candidates.
- Ensure the same deduplicated view is used for:
  - the injected `retrieval_context_reminder`,
  - `retrieval_candidates` message metadata,
  - `retrieval_candidate_count` perf telemetry,
  - the local `debug perf` summary (`SCOPE-026`).
- Add a unit-test fixture that reproduces repeated-path and empty-string lists
  and asserts the injected reminder and metadata contain each path once.
- Record the pre-dedupe and post-dedupe counts in the perf sample if a small
  additive field is needed (coordinate with `SCOPE-029`; do not add a schema
  version bump unless required).

## Execution policy (owner, 2026-12-24)

- Implement in a dedicated temporary worktree; one card = one branch = one PR
  targeting `development`.
- Merge the PR to `development` after local verification; QA runs on the merged
  `development` build.
- After merge, leave this card in `qa` (not `done`) for later owner testing.
- Remove the worktree and merged branch before finishing; never merge to `main`.

## Non-goals

- Changing relevance, stopword handling, ranking, or activation (`SCOPE-028`).
- Changing the token budget (400) or fallback policy.
- Changing the chat display; `BUG-140` owns the compact presentation and may
  collapse duplicates defensively before this fix lands.
- Changing candidate paths already stored on older messages.

## Acceptance criteria

- [ ] A candidate list with repeated paths and empty entries produces a
      deduplicated injection with each distinct path/block once.
- [ ] Empty/whitespace candidates are dropped before budget accounting.
- [ ] `retrieval_candidates` metadata and `retrieval_candidate_count` match the
      deduplicated set (or the card explicitly records the chosen count
      semantics).
- [ ] Ranking order of the surviving candidates is unchanged.
- [ ] The token budget is not spent on duplicates; the injected reminder is
      materially smaller for the fixture.
- [ ] Tests cover duplicates, empty entries, mixed duplicates/empties, and a
      no-duplicate regression case.
- [ ] No prompt/response text is introduced into metadata or telemetry.

## Verification

- `cargo test -p opencode-scopemux` for the provider/engine candidate mapping.
- `cargo test -p opencode-session --lib retrieval` for reminder/metadata
  behavior.
- `cargo test -p opencode-util --lib perf` and the CLI perf tests if count
  semantics change.
- Live Qwen turn on `software-analysis`: confirm the injected reminder and
  metadata show one entry per distinct path for a turn that previously
  repeated the same file.

## Related

- `BUG-140` — the display gate and compact chat presentation
- `SCOPE-028` — relevance gate, stopword-aware matching, task-class activation
- `BUG-142` — perf telemetry integrity
- `SCOPE-029` — candidate-quality and task-outcome telemetry joins
- `SCOPE-023` — retrieval dimensions on perf telemetry
- `SCOPE-026` — local perf query surface
- `SCOPE-027` — analysis that exposed the duplicate/empty candidates
- `H-036` — handoff sequencing
