---
id: "SCOPE-025"
title: "Record negative and skipped retrieval provenance on transcript messages"
priority: "P1"
type: "feature"
area: "SCOPE"
spec: "wiki/workspace-intelligence.md"
status: "done"
created: "2026-12-22"
updated: "2026-12-22"
---

# Record negative and skipped retrieval provenance on transcript messages

## Summary

Write retrieval provenance onto the user message metadata for every turn where
a workspace-intelligence profile matched, including skipped and failed
retrieval, so the session transcript remains a usable qualitative cross-check
for ScopeMux evaluation. `SCOPE-023` added quantitative fields to the perf
`turn` sample; this card adds the matching labels to the transcript message
(`retrieval_provider`, `retrieval_representation`, `retrieval_candidates`,
`retrieval_fallback_reason` exist today only when a response was returned).

No new store or schema bump; message metadata is additive JSON.

## Why this exists

`create_user_message_with_retrieval` (`crates/opencode-session/src/prompt.rs:623-686`)
only inserts retrieval metadata inside `if let Some(response) = retrieval_response`.
Therefore:

- A turn with an active ScopeMux profile that skipped retrieval
  (`should_retrieve = false`) writes no retrieval metadata at all; the
  transcript cannot show that ScopeMux was active and why it did nothing.
- A turn where retrieval was attempted but returned `None`
  (`prompt.rs:530-535`) writes no metadata.
- Freshness and the active profile are not in the per-message metadata, and a
  stale/unknown map fallback is currently indistinguishable from a provider
  failure (the `SCOPE-024` fix records `stale_map` + the real freshness; the
  transcript needs the same labels for cross-checking).
- Negative cases can leave no usable transcript artifact, so qualitative
  review of a session cannot explain why a retrieval did not appear.

## Scope

In `create_user_message_with_retrieval` (`crates/opencode-session/src/prompt.rs`),
for every turn where `active_profile` is `Some` (whether retrieval ran or was
skipped), write retrieval provenance keys onto the user message's `metadata`.
When no profile matches, keep writing no `retrieval_*` keys (preserve the
existing no-profile behavior and tests).

Additive metadata keys and values (labels only; reuse the same label helpers as
`SCOPE-024`):

- `retrieval_activated`: boolean — whether retrieval was attempted.
- `retrieval_provider`: `"scopemux" | "generic" | "none"` — effective provider.
- `retrieval_profile`: active capability-profile name string.
- `retrieval_representation`: existing serialized representation value, only
  when a response exists (preserve the current serialization form).
- `retrieval_candidates`: existing list of candidate paths, only when a
  response exists (preserve current behavior; this is the only path-bearing
  key and it already exists).
- `retrieval_fallback_reason`: label string (`none`, `no_matches`,
  `unsupported_language`, `provider_unavailable`, `stale_map`) whenever a
  response exists or retrieval failed; omit on a pure skip.
- `retrieval_freshness`: label string (`fresh`, `lagging`, `stale`, `unknown`)
  whenever freshness is known/measured, including the preserved freshness on a
  stale/unknown map fallback.
- `retrieval_skip_reason`: label string (`no_objective`, `no_seeds`) when
  `retrieval_activated = false`; omit otherwise.

Rules:

- Do not fabricate representation, candidates, freshness, or fallback reason on
  a skip or failed retrieval; write only the keys that apply.
- On skip: `retrieval_activated = false`, `retrieval_provider = "none"`,
  `retrieval_profile = <name>`, `retrieval_skip_reason = <label>`; no
  representation/candidates/freshness keys.
- On failed retrieval (`None`): `retrieval_activated = true`,
  `retrieval_provider = "none"`,
  `retrieval_fallback_reason = "provider_unavailable"`; no candidates.
- On successful/fallback response: keep the existing keys/values and add
  `retrieval_activated`, `retrieval_profile`, `retrieval_freshness`, and the
  skip/fallback labels as applicable.
- Preserve other message metadata keys and the accept-time
  pre-persisted-message (`existing_id`) path; do not overwrite unrelated keys.
- Do not add prompt text, response text, snippets, or code to metadata;
  candidate paths remain only in the existing `retrieval_candidates` key for
  responses.
- Keep session-level `workspace_intelligence_profile` metadata unchanged.
- Update `wiki/workspace-intelligence.md` ("Data and provenance") to list the
  transcript metadata keys and their negative/skip semantics.

## Non-goals

- Changing perf telemetry fields (tracked by `SCOPE-024`).
- Archive indexing, querying, or filtering of message metadata
  (standards-owned; `STD-246`).
- A transcript schema or storage migration (metadata JSON is additive).
- Changing retrieval activation, fallback policy, budgets, or candidate
  selection.
- Adding candidate paths or code where none existed before.

## Acceptance criteria

- [x] A turn with a matched profile always writes `retrieval_activated`,
      `retrieval_provider`, and `retrieval_profile` on the user message,
      including skipped and failed retrieval.
- [x] A skipped retrieval writes `retrieval_activated = false`,
      `retrieval_provider = "none"`, and `retrieval_skip_reason`, with no
      fabricated representation/candidates/freshness keys.
- [x] A failed retrieval writes `retrieval_provider = "none"` and
      `retrieval_fallback_reason = "provider_unavailable"`, with no candidate
      paths.
- [x] A stale/unknown map fallback writes
      `retrieval_fallback_reason = "stale_map"` and `retrieval_freshness` =
      `stale` or `unknown`.
- [x] Successful, lagging, and no-match responses write the expected existing
      keys plus the new labels; existing key names and value serialization are
      preserved.
- [x] A turn with no matching profile writes no `retrieval_*` keys (the
      existing test stays green); unrelated message metadata keys are
      preserved.
- [x] No prompt/response text, snippets, or code are added; tests serialize
      the metadata and assert the label/key set.
- [x] `wiki/workspace-intelligence.md` is updated.

## Verification

- `cargo test -p opencode-session --lib prompt`
- `cargo test -p opencode-session --lib retrieval`
- `cargo fmt --all --check` and `cargo clippy` per CI.
- Unit tests for: matched-profile skip, failed retrieval (`None`), stale/unknown
  fallback, fresh/lagging/no-matches response, no-matching-profile absence,
  and accept-time pre-persisted message metadata preservation.
- Smoke check: a real ScopeMux session shows `retrieval_*` metadata on the user
  message for both an active retrieval and a no-objective skip.

## Dependencies

- Coupled to `SCOPE-024`: both use the same skip/fallback/freshness labels and
  edit the same retrieval-outcome block in `prompt.rs`. Land them in one PR
  (see handoff `H-035`).
- `SCOPE-026` can filter perf samples by `--session`; transcript metadata from
  this card is the qualitative counterpart for that session.

## Related

- `SCOPE-023` — retrieval dimensions on perf telemetry
- `SCOPE-024` — negative/silent retrieval outcomes on perf telemetry
- `SCOPE-026` — local read-only perf telemetry query surface
- `SCOPE-008` — full retrieval provenance / outcome data contract
- `STD-246` — standards archive ingest/query follow-up (external)
- `wiki/workspace-intelligence.md`

## Work note — 2026-12-22 (implementation merged)

- Implemented with `SCOPE-024` in PR #311 (`fb59910`), merged into
  `development` (`79f526d`); all required CI checks passed.
- Verification: focused prompt/retrieval tests passed (including new
  skip/failure/stale-map/no-match metadata assertions), `cargo fmt --all
  --check` and `SCOPEMUX_SKIP_NATIVE_BUILD=1 cargo clippy --workspace
  --all-targets` passed.
- Post-merge QA on `development` remains in this lane; `STD-246` (standards)
  must expose the new message metadata.

## QA Report — 2026-12-22 (merged `development`)

- Artifact: `target/debug/opencode-modded-rust 0.1.27` built from merged
  `development` `9badf86`.
- Unit tests: `cargo test -p opencode-session --lib prompt::tests::` (82
  passed, including retrieval metadata skip/failure/stale/no-match/no-profile
  and accept-time preservation tests) and `retrieval` (27 passed).
- Live transcript metadata (SQLite `messages.data` metadata):
  - Active retrieval, session `ses_8a8189576efb46ecb8d8c4c917eaf89f`:
    `retrieval_activated=true`, `retrieval_provider=scopemux`,
    `retrieval_profile=qwen-sail-experiment`,
    `retrieval_representation=search`, `retrieval_candidates=[.../sample.rs]`,
    `retrieval_fallback_reason=none`, `retrieval_freshness=fresh`.
  - Zero-candidate, session `ses_2c3886235c8448a9b822aadcf3730122`:
    `retrieval_candidates=[]`, `retrieval_fallback_reason=no_matches`,
    `retrieval_freshness=fresh`.
  - Generic-profile skip, session `ses_2f52b9e70fde4d4eb38ee948e00a22bb`:
    `retrieval_activated=false`, `retrieval_provider=none`,
    `retrieval_profile=generic-experiment`, `retrieval_skip_reason=no_seeds`;
    no fabricated representation/candidates/freshness keys.
  - No-profile turn, session `ses_f651e3e3aced4b4b872b739e9aa5ce49`: no
    `retrieval_*` metadata keys.
  - No-text invariant: metadata contains no prompt text, response text, code
    snippet, or code; only the existing `retrieval_candidates` path key carries
    paths.
- Result: **PASS**; card promoted `qa -> done`.
