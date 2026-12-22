---
id: "SCOPE-024"
title: "Surface negative and silent retrieval outcomes in performance telemetry"
priority: "P1"
type: "feature"
area: "SCOPE"
spec: "wiki/workspace-intelligence.md"
status: "done"
created: "2026-12-22"
updated: "2026-12-22"
---

# Surface negative and silent retrieval outcomes in performance telemetry

## Summary

Complete the retrieval dimensions `SCOPE-023` added to ORT's performance
telemetry so negative and silent ScopeMux cases are recorded with an explicit
reason instead of disappearing or being mislabeled. This is an additive change
to the existing `PerfSample` contract (`PERF_SCHEMA_VERSION` stays `1`): add
`retrieval_skip_reason`, record a fallback reason when retrieval fails or
returns nothing, and preserve the real map freshness and `stale_map` reason when
a stale/unknown map falls back to generic retrieval.

No new telemetry system, store, or schema version is introduced.

## Why this exists

`SCOPE-023` emits retrieval dimensions on `turn` records, but four
negative/silent paths are still unobservable or mislabeled in the emitted data:

- **Skipped with an active profile has no reason.** In
  `create_user_message_with_retrieval` (`crates/opencode-session/src/prompt.rs:451-535`),
  when a matching profile exists and `should_retrieve` is false, `RetrievalPerf`
  is emitted with `activated = false` and `provider = "none"`, but there is no
  reason field. A no-seed/no-objective skip, a text-only gate skip, and a
  non-ScopeMux-provider profile skip cannot be told apart.
- **Failed retrieval (`None`) has no fallback reason.** When
  `should_retrieve` is true and `retrieve_with_prompt` returns `None`,
  `prompt.rs:530-535` sets `provider = "none"` and `injected_tokens = 0`, but
  `fallback_reason` stays absent.
- **Stale/unknown map fallback loses the real freshness and reason.**
  `retrieve_from_provider` (`crates/opencode-session/src/retrieval.rs:379-420`)
  falls back to generic on `MapFreshness::Stale` or `MapFreshness::Unknown`
  (`map_response_needs_generic_fallback`, `retrieval.rs:238`), but sets
  `fallback_reason = Some(RetrievalFallbackReason::ProviderUnavailable)` and
  returns the generic response whose `freshness` is `None`. The `StaleMap`
  variant exists (`crates/opencode-types/src/retrieval.rs:215`) but is never
  emitted, and the sample cannot distinguish a stale map from a provider outage
  or an unknown map state.
- **Zero candidates has no reason.** A ScopeMux response with an empty candidate
  list and no specific reason records `candidate_count = 0` with no
  `fallback_reason`; `RetrievalFallbackReason::NoMatches` is likewise defined
  but never emitted.

Lagging maps are already kept on ScopeMux and have `freshness = "lagging"`
recorded; that behavior must remain unchanged.

## Scope

### 1. Additive `retrieval_skip_reason` field

Add optional `retrieval_skip_reason: Option<String>` to `PerfSample` and
`RetrievalPerf` in `crates/opencode-util/src/perf.rs` (`PERF_SCHEMA_VERSION`
stays `1`). It is present only when a matching profile exists and retrieval was
skipped (`retrieval_activated = false`).

Stable label vocabulary:

- `no_objective` — a ScopeMux-capable profile matched, but there are no seed
  files, no non-empty prompt text, and no session task objective.
- `no_seeds` — a matched profile whose provider is not `scopemux` and no seed
  files were provided.

When no profile matches, all retrieval fields remain absent exactly as today.

### 2. Explicit reasons for failed and empty retrieval

- When `should_retrieve` is true and the retrieval result is `None`, record
  `provider = "none"`, `injected_tokens = 0`, and
  `fallback_reason = "provider_unavailable"`.
- When a response has zero candidates and no more specific fallback reason, set
  `fallback_reason = "no_matches"`.
- Keep existing `unsupported_language` and `provider_unavailable` paths.

### 3. Preserve stale/unknown map state on fallback

When `map_response_needs_generic_fallback` triggers:

- set the fallback response's `fallback_reason` to
  `Some(RetrievalFallbackReason::StaleMap)` instead of `ProviderUnavailable`;
- preserve the measured map freshness on the returned response
  (`MapFreshness::Stale` or `MapFreshness::Unknown`) so the perf sample records
  `fallback_reason = "stale_map"` and `freshness = "stale" | "unknown"`;
- keep the generic fallback behavior and candidate results unchanged.

Do not copy `provider_notes` or any provider error string into the perf sample;
the no-text contract is unchanged.

### 4. Labels, tests, and docs

- Add a stable skip-reason label helper alongside the existing
  `retrieval_fallback_reason_label` (`crates/opencode-session/src/prompt.rs:48`)
  and cover every label with unit tests.
- Update `wiki/agent-evaluation-strategy.md` ("Continuous performance
  telemetry") with `retrieval_skip_reason` and the corrected negative-case
  semantics (`stale_map` + `freshness`, `no_matches`, provider `none` failure).
- Update `wiki/workspace-intelligence.md` ("Data and provenance") to point at
  these fields as the complete emit slice of retrieval provenance.

## Non-goals

- A new telemetry system, store, dashboard, alerting, or schema version bump.
- Transcript message metadata changes (tracked by `SCOPE-025`).
- A local telemetry read/query CLI (tracked by `SCOPE-026`).
- Archive collector/schema/query changes (standards-owned; `STD-246`).
- Changing retrieval behavior, activation, budgets, or fallback policy.
- Logging prompt/response text, candidate paths, snippets, code, or provider
  error strings in perf samples.

## Acceptance criteria

- [x] `PerfSample` has optional `retrieval_skip_reason`; `PERF_SCHEMA_VERSION`
      remains `1`; turns with no matching profile still emit no `retrieval_*`
      fields.
- [x] An active profile with skipped retrieval emits
      `retrieval_activated = false`, `retrieval_provider = "none"`, and
      `retrieval_skip_reason` (`no_objective` or `no_seeds`), while keeping the
      existing profile and budget fields.
- [x] A turn where retrieval was attempted and returned `None` emits
      `retrieval_provider = "none"`,
      `retrieval_fallback_reason = "provider_unavailable"`, and
      `retrieval_injected_tokens = 0`.
- [x] A stale/unknown map fallback emits `retrieval_provider = "generic"`,
      `retrieval_fallback_reason = "stale_map"`, and
      `retrieval_freshness = "stale" | "unknown"`.
- [x] A zero-candidate response with no other reason emits
      `retrieval_fallback_reason = "no_matches"`.
- [x] Unit tests cover every skip/fallback label and assert serialized samples
      contain no prompt text, response text, candidate paths, snippets, code, or
      provider error text.
- [x] The `OPENCODE_PERF_TELEMETRY=0` kill switch and bounded non-blocking
      writer are unchanged; existing `SCOPE-023` telemetry tests stay green.
- [x] `wiki/agent-evaluation-strategy.md` and `wiki/workspace-intelligence.md`
      are updated.

## Verification

- `cargo test -p opencode-util --lib perf`
- `cargo test -p opencode-session --lib retrieval`
- `cargo test -p opencode-session --lib prompt`
- `cargo fmt --all --check` and `cargo clippy` per `.github/workflows/ci.yml`
  (skipping the native build locally when needed).
- Serialized-sample assertions for the no-text invariant and the new labels.
- Smoke check: run ORT with a matching ScopeMux profile on a text-only prompt
  with no objective and confirm the emitted `turn` sample carries
  `retrieval_activated = false` and `retrieval_skip_reason`.

## Dependencies

- Builds directly on `SCOPE-023` (retrieval dimensions on `PerfSample`).
- Coupled to `SCOPE-025`, which mirrors the same labels onto transcript message
  metadata; both should land as one PR (see handoff `H-035`).
- `SCOPE-026` consumes the new fields and labels on the local query surface.

## Related

- `SCOPE-023` — emit slice of retrieval dimensions
- `SCOPE-025` — transcript message provenance for negative/skip cases
- `SCOPE-026` — local read-only perf telemetry query surface
- `SCOPE-008` — full retrieval provenance / outcome data contract
- `FUTURE-PROOFING-017` — ScopeMux measurement and keep/expand/retire
- `FUTURE-PROOFING-018` — continuous fleet-wide performance telemetry
- `STD-246` — standards archive ingest/query follow-up (external)
- `wiki/agent-evaluation-strategy.md`, `wiki/workspace-intelligence.md`

## Work note — 2026-12-22 (implementation merged)

- Implemented in PR #311 (`fb59910`) on
  `feature/SCOPE-024-025-retrieval-negative-case-telemetry-and-metadata`,
  merged into `development` (`79f526d`); all required CI checks passed.
- Verification: `cargo test -p opencode-util --lib perf` (6 passed),
  `cargo test -p opencode-session --lib retrieval` (27 passed),
  `cargo test -p opencode-session --lib perf` (7 passed), focused prompt
  retrieval tests passed, `cargo fmt --all --check` and
  `SCOPEMUX_SKIP_NATIVE_BUILD=1 cargo clippy --workspace --all-targets` passed.
- Post-merge QA on `development` remains in this lane; `STD-246` (standards)
  remains the external archive-ingest follow-up.

## QA Report — 2026-12-22 (merged `development`)

- Artifact: `target/debug/opencode-modded-rust 0.1.27` built from merged
  `development` `9badf86` (includes PR #311 and the PR #297 candidate
  refinement).
- Unit tests: `cargo test -p opencode-util --lib perf` (9 passed),
  `cargo test -p opencode-session --lib retrieval` (27 passed),
  `cargo test -p opencode-session --lib prompt::tests::` (82 passed);
  `cargo fmt --all --check` and CI `check`/`clippy`/`test`/`native` green.
- Live ScopeMux QA (isolated server, workspace `ws-scopemux`, profile
  `qwen-sail-experiment`, Sail Qwen):
  - Active retrieval, session `ses_8a8189576efb46ecb8d8c4c917eaf89f`: log
    `provider=scopemux profile="qwen-sail-experiment" representation=Search candidates=1 budget=400 fallback_reason="none"`;
    turn sample `retrieval_activated=true`, `retrieval_provider=scopemux`,
    `retrieval_profile=qwen-sail-experiment`, `retrieval_representation=search`,
    `retrieval_candidate_count=1`, `retrieval_budget=400`,
    `retrieval_fallback_reason=none`, `retrieval_freshness=fresh`,
    `retrieval_latency_ms=0.650042`, `retrieval_injected_tokens=100`.
  - Zero-candidate, session `ses_2c3886235c8448a9b822aadcf3730122`: log
    `provider=scopemux ... candidates=0 ... fallback_reason="no_matches"`;
    turn sample `retrieval_candidate_count=0`,
    `retrieval_fallback_reason=no_matches`, `retrieval_freshness=fresh`.
  - Generic-profile skip, session `ses_2f52b9e70fde4d4eb38ee948e00a22bb`:
    turn sample `retrieval_activated=false`, `retrieval_provider=none`,
    `retrieval_profile=generic-experiment`, `retrieval_skip_reason=no_seeds`.
  - No-profile turn, session `ses_f651e3e3aced4b4b872b739e9aa5ce49`
    (`opencode-go/deepseek-v4.1-flash`): turn sample and user metadata contain
    no `retrieval_*` fields.
  - Kill switch: server started with `OPENCODE_PERF_TELEMETRY=0`, session
    `ses_fffa5fd0d5354a1a9cec5a7d04c4041f` still logged
    `provider=scopemux candidates=1`, and the perf file was absent (emission
    suppressed).
  - No-text invariant: serialized turn sample and user metadata contain no
    prompt text, code snippet, or response text; metadata carries only the
    existing `retrieval_candidates` path.
  - `no_objective` skip is covered by
    `active_profile_without_objective_emits_skipped_retrieval_perf` (data-only
    file part; the HTTP prompt route rejects empty text); failed/stale paths are
    covered by `timed_out_map_build_falls_back_to_generic_with_reason`,
    `stale_or_unknown_map_fallback_preserves_freshness_and_reason`, and
    `retrieval_message_metadata_surfaces_negative_and_fallback_cases`.
- Result: **PASS**; card promoted `qa -> done`.
