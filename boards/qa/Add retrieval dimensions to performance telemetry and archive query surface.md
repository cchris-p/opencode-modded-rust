---
id: "SCOPE-023"
title: "Add retrieval dimensions to performance telemetry and archive query surface"
priority: "P1"
type: "feature"
area: "SCOPE"
spec: "wiki/workspace-intelligence.md"
status: "qa"
created: "2026-12-20"
updated: "2026-12-20"
---

# Add retrieval dimensions to performance telemetry and archive query surface

## Summary

Make ScopeMux measurable from structured data by extending ORT's existing
performance telemetry with additive retrieval dimensions, and verify the
archive query surface can expose retrieval metadata.

This is the concrete emit slice of the Workspace Intelligence measurement path.
It does **not** build a new telemetry system: it extends the existing
`PerfSample` JSONL contract (`FUTURE-PROOFING-018` / `FEAT-102`) and the
existing archive ingest path (`STD-199` / `STD-238`). The session transcript
remains the qualitative source; this card makes the quantitative join possible.

## Why this exists

The board already committed to measuring ScopeMux against generic retrieval
(`FUTURE-PROOFING-017`: tokens per successful task, context precision/recall,
p50/p95 latency, freshness, fallback rate, cost per successful task) and to
recording retrieval provenance (`SCOPE-008`). Today the durable perf sample
contract has **no retrieval dimensions**:

- `PerfSample` in `crates/opencode-util/src/perf.rs` has turn, TUI, runtime,
  history, memory, and paging fields, but no provider/profile/representation/
  candidates/budget/fallback/freshness/latency/injected-token fields.
- Retrieval evidence exists only as (a) a server log line
  `retrieval provider selected` in `crates/opencode-session/src/prompt.rs`, and
  (b) per-message metadata keys `retrieval_provider`,
  `retrieval_representation`, `retrieval_candidates`, and
  `retrieval_fallback_reason` written in the same file.

The transcript is good for qualitative discovery (what helped, failure
narratives, feature ideas) but is prose and does not support aggregate
outcome-joined measurement. Negative cases (ScopeMux active but skipped,
silent fallback, stale/unknown freshness) can leave no usable transcript
artifact. Without structured retrieval dimensions, the keep/expand/retire
decision cannot be answered from data.

## Scope

### 1. Additive retrieval fields on the perf sample (`opencode-util`)

Add optional, additive fields to `PerfSample` (`PERF_SCHEMA_VERSION` stays 1)
in `crates/opencode-util/src/perf.rs`:

- `retrieval_activated: bool` — whether a retrieval attempt ran for the turn.
- `retrieval_provider: Option<String>` — effective provider after fallback
  (`scopemux` | `generic` | `none`).
- `retrieval_profile: Option<String>` — active capability-profile name, or
  `none` when a ScopeMux profile was active but none matched; absent when no
  workspace-intelligence profile was involved.
- `retrieval_representation: Option<String>` — selected representation label
  (e.g. `search`, `delta`, `anchors`, `review`).
- `retrieval_candidate_count: Option<u64>` — number of candidates returned.
- `retrieval_budget: Option<u64>` — token budget applied to the retrieval slice.
- `retrieval_fallback_reason: Option<String>` — `none`, `no_matches`,
  `unsupported_language`, `provider_unavailable`, `stale_map`, etc., matching
  the existing fallback vocabulary.
- `retrieval_freshness: Option<String>` — `fresh` | `lagging` | `stale` |
  `unknown` when the provider reports it.
- `retrieval_latency_ms: Option<f64>` — wall time spent in the retrieval call
  (including provider selection/fallback), measured around
  `retrieve_with_prompt`.
- `retrieval_injected_tokens: Option<u64>` — estimated tokens of the injected
  map-backed context reminder; `0` when nothing was injected.

Privacy/no-text constraint is unchanged: **no prompt text, response text,
candidate paths, code snippets, or file contents** may be added to perf
samples. Counts, labels, and timings only. (Candidate paths already exist on
message metadata and stay there; they are not copied into perf samples.)

### 2. Wire retrieval dimensions into the turn sample (`opencode-session`)

In `crates/opencode-session/src/prompt.rs`:

- The retrieval result is computed before `TurnPerf` is created
  (`retrieval_response` around the retrieval block; `TurnPerf::new` later in
  the turn loop). Pass a compact retrieval summary into `TurnPerf` /
  `PerfSample` so the single emitted `record_type = "turn"` record carries the
  dimensions.
- Measure retrieval latency around the retrieval call and capture provider,
  profile, representation, candidate count, budget, fallback reason, freshness,
  and injected-token estimate.
- Capture negative/skip cases:
  - When `should_retrieve` is false because no matching profile exists, leave
    the retrieval fields absent (do not pollute generic turns).
  - When a matching ScopeMux profile exists but retrieval is skipped (e.g.
    empty objective), emit `retrieval_activated = false` with the active profile
    so silent skips are visible.
  - When fallback to generic occurs, record the effective provider and
    `fallback_reason`.
- Keep the existing non-blocking bounded writer and kill switch
  (`OPENCODE_PERF_TELEMETRY=0` / `perfTelemetry.enabled=false`) unchanged.
- Do not change retrieval/activation behavior, budgets, or fallback policy.

### 3. Archive query surface (verify + linked standards follow-up)

- Verify whether the central session archive ingest/query surface
  (`STD-199`/`STD-238`, standards-owned) exports or filters the existing
  `retrieval_*` message metadata and the new additive perf fields.
- This repo owns only emit + docs; archive schema/ingest/query is standards-owned.
  Open/link a standards follow-up card for:
  - ingesting the new additive `retrieval_*` perf fields, and
  - exposing/filtering retrieval provenance (perf fields and/or message
    metadata) on the archive query surface so transcripts and telemetry can be
    cross-checked.
- Do not write into the archive from ORT.

### 4. Documentation

- Update `wiki/agent-evaluation-strategy.md` ("Continuous performance
  telemetry") with the new additive retrieval fields and their no-text
  constraint.
- Update `wiki/workspace-intelligence.md` ("Data and provenance") to point at
  these telemetry fields as the emit slice of retrieval provenance.

## Non-goals

- A new telemetry system, store, dashboard, or alerting.
- Outcome/task-success/review/board-transition joins or a governed training
  export (those remain `SCOPE-008` / `FUTURE-PROOFING-009`).
- The 20-task / 10-subagent measurement program and keep/expand/retire decision
  (`FUTURE-PROOFING-017`).
- Logging candidate paths, snippets, code, or prompt/response text in perf
  samples.
- Changing retrieval behavior, activation, budgets, or fallback.
- Implementing archive ingest/schema/query in this repository (standards-owned).
- Changing transcript capture.

## Acceptance criteria

- [x] `PerfSample` has the additive optional retrieval fields listed above;
      `PERF_SCHEMA_VERSION` remains 1 and existing consumers remain compatible.
- [x] A `turn` record emits retrieval dimensions when retrieval ran, including
      provider, profile, representation, candidate count, budget, fallback
      reason, freshness, latency, and injected tokens.
- [x] A turn with an active ScopeMux profile but skipped retrieval emits
      `retrieval_activated = false`; a turn with no matching profile leaves the
      retrieval fields absent.
- [x] A fallback turn records the effective provider and `fallback_reason`.
- [x] No prompt/response text, candidate paths, snippets, or code appear in the
      emitted perf sample; a unit test asserts the no-text invariant.
- [x] Kill switch still suppresses emission; writer remains non-blocking and
      bounded.
- [x] `wiki/agent-evaluation-strategy.md` and `wiki/workspace-intelligence.md`
      are updated.
- [x] The archive ingest/query check is recorded, and a standards follow-up
      card is linked for the new fields and metadata queryability (`STD-246`).
- [x] Tests cover serialization, activated/not-activated/fallback cases,
      latency/injected-token capture, and backward-compatible JSON.

## Technical constraints / affected areas

- `crates/opencode-util/src/perf.rs` — `PerfSample` additive fields, serde
  defaults/skip-none, serialization tests.
- `crates/opencode-session/src/perf.rs` — `TurnPerf` setters for the retrieval
  summary.
- `crates/opencode-session/src/prompt.rs` — capture retrieval latency and
  summary, pass into `TurnPerf`; keep existing metadata/log behavior.
- `crates/opencode-types/src/retrieval.rs` — existing `RetrievalResponse`
  vocabulary (`provider`, `representation`, `fallback_reason`, `freshness`,
  `estimated_tokens`) is the source of truth; no new retrieval types.
- `wiki/agent-evaluation-strategy.md`, `wiki/workspace-intelligence.md`.

## Sequencing

- Recommended: treat this as the emit prerequisite for `FUTURE-PROOFING-017`,
  implemented when the measurement begins or after the `SCOPE-020` owner
  live-usage gate is exercised. It does not change activation and does not
  require the owner gate to implement, but the measurement program itself must
  not start ahead of `SCOPE-020` per that card's rule.
- Transcript/work-log evidence collected during the `SCOPE-020` owner window
  remains the qualitative input; this card adds the structured quantitative
  layer.

## Verification

- `cargo fmt --all --check`
- `cargo clippy -p opencode-util -p opencode-session --all-targets`
- `cargo test -p opencode-util perf:: -- --test-threads=1`
- `cargo test -p opencode-session perf:: --lib -- --test-threads=1`
- Live turn sample on a ScopeMux-active profile: confirm `samples.jsonl` `turn`
  record carries `retrieval_*` fields; confirm a generic-profile turn leaves
  them absent; confirm `OPENCODE_PERF_TELEMETRY=0` suppresses them.
- Archive read check: confirm new fields survive collector/index/query once the
  linked standards follow-up lands.

## Related

- `SCOPE-008` — Feed retrieval provenance and map outcomes into the data
  flywheel (full data contract/outcome join; this card is its emit slice).
- `FUTURE-PROOFING-017` — Measure ScopeMux against generic retrieval and set
  keep-expand-retire criteria (primary consumer).
- `FUTURE-PROOFING-009` — Define the owned data-flywheel contract.
- `FUTURE-PROOFING-018` — Continuous fleet-wide performance telemetry (base
  contract this extends).
- `FEAT-102` — Extend performance telemetry with long-session history, memory,
  and paging dimensions (additive-field precedent).
- `SCOPE-020` — ScopeMux live-usage and owner-QA gate (ordering boundary).
- standards `STD-199` / `STD-238` — archive ingest/schema/query surface.
- standards `STD-246` — ingest SCOPE-023 retrieval telemetry and expose
  retrieval provenance in the archive (follow-up card, created 2026-12-20).
- `wiki/agent-evaluation-strategy.md`, `wiki/workspace-intelligence.md`,
  `invariants/workspace-intelligence.md`, `wiki/decision-log-egress.md`.

## Dev Notes — 2026-12-20 (implementation)

- **`opencode-util` `perf.rs`**: added `RetrievalPerf` and ten additive,
  optional `retrieval_*` fields on `PerfSample` with
  `#[serde(default, skip_serializing_if = "Option::is_none")]` so generic turns
  omit them entirely; `PERF_SCHEMA_VERSION` stays 1. `RetrievalPerf::apply_to`
  maps them onto a sample.
- **`opencode-session` `perf.rs`**: `TurnPerf` carries `retrieval:
  Option<RetrievalPerf>`, exposed via `set_retrieval`; `build_sample` applies
  it to the emitted `turn` record.
- **`opencode-session` `prompt.rs`**: `create_user_message` is now a thin
  wrapper over `create_user_message_with_retrieval`, which measures retrieval
  latency around `retrieve_with_prompt`, records provider/representation/
  candidate count/fallback/freshness and injected-reminder token estimate
  (`CompactionEngine::estimate_tokens`), and returns `Option<RetrievalPerf>`
  (absent when no profile matched). `prompt_with_update_hook_and_handoff`
  passes it into `loop_inner`; `resume_session` passes `None`.
- **`opencode-session` `retrieval.rs`**: `representation_label` is
  `pub(crate)` and a `freshness_label` helper was added for telemetry labels.
- **Docs**: `wiki/agent-evaluation-strategy.md` documents the retrieval fields;
  `wiki/workspace-intelligence.md` "Data and provenance" points at the emit
  slice.
- **Archive check**: `session-archive`'s collector uses an allowlist
  (`PERF_FIELD_ALLOWLIST`) that does not include the `retrieval_*` fields, and
  `perf_samples` has no columns for them; message metadata (`retrieval_*`) is
  also not indexed/filterable (transcript `show` only). Standards follow-up
  card `STD-246` was created and committed in `~/standards` for collector
  allowlist, additive `perf_samples` migration/query, and transcript metadata
  exposure.

## Verification (2026-12-20)

- `cargo fmt --all -- --check` — pass.
- `cargo check -p opencode-util -p opencode-session --all-targets` (with
  `SCOPEMUX_SKIP_NATIVE_BUILD=1`) — pass.
- `cargo clippy -p opencode-util -p opencode-session --all-targets` — no new
  warnings in the changed code (repo-wide pre-existing warnings remain).
- `cargo test -p opencode-util perf:: -- --test-threads=1` — 6 passed
  (includes `retrieval_dimensions_are_additive_and_text_free`).
- `cargo test -p opencode-session --lib perf:: -- --test-threads=1` — 4 passed
  (includes `turn_sample_carries_retrieval_dimensions`).
- `cargo test -p opencode-session --lib retrieval_perf -- --test-threads=1` —
  3 passed (activated, skipped, no-profile cases).
- `cargo test -p opencode-session --lib retrieval_telemetry_labels -- --test-threads=1`
  — 1 passed (fallback/freshness label coverage).
- `cargo test -p opencode-session --lib text_only_prompt -- --test-threads=1`
  — 2 passed (existing retrieval metadata tests unchanged).

## Resolved decisions (owner, 2026-12-20)

- Card created from the telemetry-vs-transcript analysis; refined to
  implementation-ready. Owner confirmed the recommended decisions and the card
  is ready for implementation.
- **Confirmed:** perf samples carry counts/labels/timings only; candidate paths,
  snippets, code, and prompt/response text stay out of perf samples (candidate
  paths remain on message metadata only).
- **Confirmed:** emit `retrieval_activated=false` only when a matching ScopeMux
  profile exists but retrieval is skipped; leave retrieval fields absent for
  generic turns.

## Merged — awaiting QA (2026-12-20)

- PR #305 merged into `development` at `06641b1`; feature branch
  `feature/scope-023-retrieval-telemetry` deleted remotely and locally; the
  temporary worktree was removed and the main checkout returned to a synced
  `development`.
- All CI checks passed (fmt, clippy, check, test, native ubuntu-22.04).
- Card remains in `qa` until a QA report is recorded or the owner explicitly
  completes it.
- QA on merged `development`: build with `ort-build` and verify a ScopeMux-active
  turn's `perf/samples.jsonl` `turn` record carries `retrieval_*` fields, a
  generic-profile turn omits them, and `OPENCODE_PERF_TELEMETRY=0` suppresses
  them.
## Release and fleet deploy — 2026-12-20

- Release PR #306 (`development -> main`) merged at `fa20a87`; immutable
  `v0.1.25` published at
  https://github.com/cchris-p/opencode-modded-rust/releases/tag/v0.1.25
  (manifest commit `fa20a8741ee6bfd28de0b377b7e336dd8ceebd9f`, version `0.1.25`,
  all 14 assets, `scopemux_pin=015e7929c403592ca75176fc9888b2f83af8d51b`,
  `queries_key=73aa2ff86776cc85`).
- Release workflow run `50680240676` succeeded (Linux build, macOS build,
  publish).
- Fleet deploy via `standards-deploy-ort-poll` on `matrillobase1`: state is now
  `v0.1.25 fa20a8741ee6bfd28de0b377b7e336dd8ceebd9f`; report
  `standards-deploy-ort-20261220T212503Z.tsv` shows `jasper`, `webapps`,
  `matrillobase1`, `matrillosub1`, and `j8rsxy` verified at `fa20a87`
  (previous `efa5855`).
- `matrillobase1` verified directly: installed
  `~/.local/share/ort/bin/fa20a8741ee6bfd28de0b377b7e336dd8ceebd9f/opencode-modded-rust`
  reports `opencode-modded-rust 0.1.25`; `current` symlink points at that rev.
- Inactive machines skipped: `webappssub1`/`webappssub2` (disabled),
  `moldavite` (pending). Active but unreachable and skipped as before:
  `matrillosub2`, `xp-farmer`, `panda-express`.
- Card remains in `qa` until a QA report is recorded or the owner explicitly
  completes it.
