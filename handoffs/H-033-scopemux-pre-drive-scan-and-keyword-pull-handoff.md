---
id: "H-033"
title: "SCOPE-021..022 ScopeMux pre-drive scan + keyword pull - Handoff"
status: "complete"
created: "2026-12-18"
updated: "2026-12-18"
owner: ""
target: "development"
blocked_reason: ""
needs_human: "Owner pre-drive tests on SCOPE-021/SCOPE-022 and final ScopeMux sign-off on SCOPE-020"
items: ["SCOPE-021", "SCOPE-022"]
---

# SCOPE-021..022 ScopeMux pre-drive scan + keyword pull - Handoff

## Objective

Implement the two owner pre-drive test items for driving with ScopeMux, in
order, so both pass before a `SCOPE-020` ScopeMux pass is recorded:

1. `SCOPE-021` - init-time workspace/relevant-repo scanning, persisted derived
   map collection reuse, and configurable refresh cadence.
2. `SCOPE-022` - required "core-idea keyword pull" search index so anchorless
   prompts pull candidate InfoBlocks by keyword instead of grepping.

Both cards are required gates on `SCOPE-020` (ScopeMux live-usage and owner-QA
gate). The `(2)` quality test blocks the path forward and is part of the main
gate, not an optional follow-on. `SCOPE-020` itself stays open until the owner
records the live-usage/QA sign-off.

## Refinement status

Both cards passed the refinement gate on 2026-12-18 after owner answers:

- `SCOPE-021`: persist the derived map cache to disk; identify relevant repos
  by explicit config only.
- `SCOPE-022`: implement the postings index in `scopemux-core`; include
  required per-block top-8 core-idea keywords; one core-owned tokenizer/query
  path; incremental result must equal full rebuild.

## Required reading and constraints

- `AGENTS.md` (ScopeMux integration scope; ScopeMux PR work in this repo must
  use a separate git worktree), `invariants/workspace-intelligence.md`,
  `invariants/providers.md`, `invariants/integration-scope.md`,
  `invariants/retrieval.md`.
- `wiki/workspace-intelligence.md`, `wiki/scopemux-map-integration.md`.
- Upstream engine: `$HOME/apps/scopemux-core` (`core/include/scopemux/`,
  `core/src/parser/project_context/`, tests). Upstream `scopemux-core` changes
  are in-scope deliverables per `invariants/integration-scope.md`.
- Pin bump workflow in this repo: `scripts/bump-scopemux-pin.sh <rev>` and
  `scripts/fetch-scopemux-core.sh --check`.
- Non-negotiable invariants: generic provider remains default/fallback;
  ScopeMux stays optional, capability-profile activated, and evidence-only (no
  task stage/verification/review/completion authority); grep stays for exact
  literal/regex, prose/Markdown/unsupported languages, stale/absent maps, and
  no-match fallback; no markdown/prose parsing as code; no embeddings/LLM in
  v1; no cross-root graph edges or distributed map.

## Dependencies and ordering

**Strict order: `SCOPE-021` then `SCOPE-022`.** Reason (inferred from the
cards and shared ownership):

- Both change the same `scopemux-core` project-context/tiered-context area and
  each requires a core pin bump in this repo; concurrent work creates rebase
  conflicts and double pin-bump churn.
- `SCOPE-021` establishes the init/prewarm lifecycle and the persisted derived
  map/search cache. `SCOPE-022` adds keyword postings and per-block keywords to
  that derived store, so landing `SCOPE-021` first lets `SCOPE-022` extend the
  cache schema/correctness tests instead of reworking them.
- The operational prerequisite (warm/reusable map) should be verified before
  judging keyword-pull retrieval quality.
- `SCOPE-020` is blocked by both; it remains the owning owner-gate card.

Parallel-safe work: within an item, test scaffolding, docs, and config/schema
edits that do not touch `tiered_context.c` can proceed alongside others; across
items, do not run concurrent core edits/pin bumps. Keep one core PR + one
product PR per item and merge/QA sequentially.

## Phase 0 - preparation (both items)

1. Confirm checkout is synced to the PR base (`development`) and create a
   separate worktree/branch for the `SCOPE-021` product PR; prepare a
   corresponding branch in `$HOME/apps/scopemux-core` if core changes are needed.
2. Capture baseline behavior/evidence: current lazy map build, single-root scan,
   in-memory-only maps, watcher-only refresh, `text_only_search_terms`
   per-term loop, and substring search.
3. Read the refined cards in full: `boards/todo/init-time-workspace-scan-and-refresh-cadence.md`
   (`SCOPE-021`) and `boards/todo/candidate-core-idea-keyword-pull.md`
   (`SCOPE-022`).

## Phase 1 - `SCOPE-021` init-time scan, cache reuse, refresh cadence

Implement the card's Scope and Acceptance criteria; keep these decisions fixed:

- **Init prewarm:** once the resolved workspace-intelligence profile selects
  ScopeMux for the active model, start the map build in the background at
  server/TUI workspace init, before the first prompt. Generic/unmatched profiles
  do not prewarm. Startup stays non-blocking; bounded readiness wait and
  `unknown` fallback remain.
- **Relevant repos:** add validated `WorkspaceIntelligenceMapConfig` at
  `workspaceIntelligence.map` (`scanOnInit` default true, `relevantRepos` default
  empty, `refreshIntervalMs` default 60000 / `0` disables, `debounceMs` default
  100, `idleTtlMs` default 1800000, `buildTimeoutMs` default 5000; keep
  `OPENCODE_SCOPEMUX_BUILD_TIMEOUT_MS` override precedence). `relevantRepos`
  are explicit only (no auto-discovery), resolved relative to the workspace root
  or absolute when explicit, deduped/canonicalized, governed by the shared
  ignore/language policy. Keep one map per canonical root: each relevant root
  gets its own registry map/cache/watcher; provider acquires/queries the
  workspace plus configured roots and merges candidates; no cross-root edges.
- **Persisted derived cache:** store per-root derived artifacts under
  `dirs::cache_dir()/opencode/scopemux/maps/<root-key>/`, keyed by canonical
  root + `scopemux-core` pin/query-set version + map schema version + per-file
  content fingerprint (hash + mtime). Add derived snapshot save/load in
  `scopemux-core` (distinct from durable plan-node JSON store, `WI-031`) if
  missing; supervisor validates/loads/writes/reconciles. Reuse unchanged files,
  incrementally update changed/new, drop removed; missing/corrupt/version-mismatched
  cache triggers clean rebuild with no stale exposure. Never cache or wipe
  durable plan state.
- **Periodic refresh:** watcher remains fast path; background tick at
  `refreshIntervalMs` rescans/reconciles missed/out-of-band changes through the
  incremental path, updating revision/freshness like a normal batch.
- **Lifecycle:** wire idle sweep and clean shutdown; no orphan workers/watchers.

Implementation steps:

1. Upstream `scopemux-core`: add/verify derived snapshot save/load APIs and
   tests if the cache requires them; merge into core repo and record the merge
   revision.
2. Product repo: config schema/validation, prewarm hook/registry lifecycle,
   relevant-root acquisition/merge, cache persistence/reconciliation, periodic
   tick, sweep/shutdown wiring.
3. Bump the core pin in this repo (`scripts/bump-scopemux-pin.sh <rev>`,
   `scripts/fetch-scopemux-core.sh --check`), rebuild native provider.

Verification / completion gate before starting `SCOPE-022`:

- Tests for config parsing/precedence/invalid values, prewarm active vs generic
  profile, relative+external relevant roots and merged candidates, cache
  round-trip/reuse, cache corruption/version+mismatch rebuild, impossible stale
  exposure, periodic missed-event reconcile, sweep/shutdown.
- `cargo test -p opencode-scopemux -p opencode-config -p opencode-session --features native`
  plus repo lint/typecheck (`cargo fmt --check`, `cargo clippy` as applicable)
  and `ort-build`/native bundle verification.
- Manual owner pre-drive check: start `ort` in a supported workspace; confirm
  map build starts at init and a text-only prompt logs ScopeMux; edit a file
  and confirm freshness updates; exercise periodic tick after a missed event.
- Record implementation/QA evidence on `SCOPE-021`, merge PR to `development`,
  move card to `qa` with evidence; record pre-drive result on `SCOPE-020`.

## Phase 2 - `SCOPE-022` core-idea keyword pull

Implement the card's Scope and Acceptance criteria; keep these decisions fixed:

- **Owner/core:** postings index, tokenization, stopwords, IDF/BM25-style
  scoring, and query path live in `scopemux-core` (`tiered_context.c` and
  header/FFI); no long-lived Rust-side second index. Provider only adapts the
  core keyword query and emits `RetrievalCandidate` evidence.
- **Index-time:** tokenize each InfoBlock's searchable text (split
  camelCase/snake_case/kebab, paths/qualified names; drop stopwords/1-char
  tokens); build `term -> [(block_id, field-weighted tf)]` postings with field
  boosts and workspace IDF; derive required compact deterministic top-8
  core-idea keywords per InfoBlock (parsed and projected plan blocks alike; no
  LLM/embeddings); store in the derived index.
- **Query-time:** provider sends the anchorless/text-only objective once (no
  per-term loop) to the core keyword query; core extracts terms and scores
  blocks with BM25/IDF, preserving exact symbol/name and anchor/related boosts;
  return top-k under token budget with matched terms, `block_id`, provenance,
  heuristic confidence, freshness. Retire or confine `text_only_search_terms`
  to non-map fallback so there is one tokenizer. Preserve anchored `Search`
  behavior.
- **Incremental:** update postings + per-block keywords through the existing
  dirty-set/InfoBlock rebuild path; incremental result must equal full rebuild.
  Keep grep fallback paths unchanged.

Implementation steps:

1. Upstream `scopemux-core`: extend the search index with postings + per-block
   keywords, core query API/FFI, incremental invalidation, and C tests. Merge
   and record revision.
2. Product repo: extend `opencode-scopemux` FFI/engine/provider (`Search`
   text-only path and `code_search` map path) to use one keyword query and map
   results to shared evidence; update/retire `text_only_search_terms`;
   keep fallbacks and anchored behavior.
3. Bump the core pin, rebuild native provider, run tests.

Verification / completion gate:

- Native C tests for tokenization, field weights, IDF/BM25, top-8 keyword
  derivation, matched-term provenance, anchor/exact boosts, budget truncation,
  incremental == full-rebuild equivalence.
- Rust/provider tests for anchorless text-only retrieval with blocks/matched
  terms, edit updates postings, stale/absent fallback, grep fallback still
  triggers, anchored behavior unchanged.
- `cargo test -p opencode-scopemux -p opencode-session -p opencode-tool --features native`,
  `scripts/fetch-scopemux-core.sh --check`, `ort-build`/native bundle
  verification, repo lint/typecheck.
- Owner quality test (owner-only, record on `SCOPE-020`): run a recorded
  anchorless prompt set comparing ScopeMux keyword pull vs grep/generic;
  expected file/block appears in returned candidates at acceptable latency and
  token cost with matched terms visible. Record the prompt set, returned
  candidates/matched terms, tokens, latency, pass/fail. This quality test is a
  required gate for `SCOPE-020`.
- Record implementation/QA evidence on `SCOPE-022`, merge PR to `development`,
  move card to `qa` with evidence.

## Final handoff completion

- Both covered PRs (upstream core changes + product changes/pin bumps) merged
  to their integration branches; `SCOPE-021` and `SCOPE-022` in `qa` (or `done`
  if owner/QA evidence is recorded) with dev/QA notes.
- `SCOPE-020` updated with the pre-drive test results for `SCOPE-021` and
  `SCOPE-022`; it remains open until the owner records full live daily-driver
  usage and explicit sign-off.
- No orphaned ScopeMux QA servers/workers; no unrelated driver sessions killed.
- Handoff status moves to `complete` only when every covered PR is merged; if
  owner sign-off is still pending, record that in `needs_human`/`SCOPE-020` and
  leave `SCOPE-020` open.

## Implementation sequence (copy/paste)

1. Prep: sync `development`, create SCOPE-021 worktree + core branch, capture
   baseline.
2. `SCOPE-021` upstream core (derived snapshot API if needed) -> merge, record
   revision.
3. `SCOPE-021` product config/lifecycle/prewarm/relevant-roots/cache/periodic
   tick/lifecycle -> pin bump -> tests -> owner pre-drive test -> PR
   `development` -> `qa`.
4. `SCOPE-022` upstream core (postings + top-8 keywords + keyword query +
   incremental tests) -> merge, record revision.
5. `SCOPE-022` product provider/FFI/evidence wiring + tokenizer consolidation
   -> pin bump -> tests -> owner quality test recorded on `SCOPE-020` -> PR
   `development` -> `qa`.
6. Confirm both cards have evidence, `SCOPE-020` has both pre-drive results,
   then hand back to owner for the final ScopeMux live-usage gate.

## Completion — 2026-12-18

- Upstream core PR: https://github.com/cchris-p/scopemux-core/pull/41
  (merged to `development` at `015e7929c403592ca75176fc9888b2f83af8d51b`).
- Product PR: https://github.com/cchris-p/opencode-modded-rust/pull/300
  (merged to `development` at `ea3fd9f`); pin bumped to the merged core commit.
- Both covered cards (`SCOPE-021`, `SCOPE-022`) moved to `qa` with evidence.
- Owner pre-drive/QA tests on mb1 remain outstanding and are recorded on
  `SCOPE-020`; `SCOPE-020` remains open/owner-gated. Handoff PRs are merged and
  cleaned up; no implementation work remains for this handoff.
- Released as `v0.1.23` (main `204c3ff`); fleet deploy verified `matrillobase1`
  (mb1) and other reachable active machines at that revision on 2026-12-19.
