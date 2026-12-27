---
id: "SCOPE-021"
title: "Init-time workspace scan and refresh cadence for the ScopeMux map"
priority: "P1"
type: "feature"
area: "SCOPE"
spec: "wiki/workspace-intelligence.md"
status: "qa"
created: "2026-12-18"
updated: "2026-12-18"
---

# Init-time workspace scan and refresh cadence for the ScopeMux map

> **Gate mapping:** Required prerequisite for `SCOPE-020` (ScopeMux live-usage
> and owner-QA gate). The owner will test this before driving with ScopeMux;
> it is part of the main testing path, not optional.

## Summary

ScopeMux currently builds a workspace map lazily on the first retrieval/tool
call and only for the open workspace, with watcher-driven incremental updates
afterwards. This card covers the owner's first pre-drive test item: scan the
workspace (and configured relevant repos) on `ort` init, reuse map
collections/derived state rather than rescanning from scratch, and refresh
periodically on a configurable cadence.

## Source request (2026-12-18)

> 1. Init-time scan/refresh cadence — scan workspace + relevant repos on ort
> init, reuse collections, refresh periodically with configurable cadence.

## Current behavior and gap

Verified in this checkout (2026-12-18):

- **Lazy, not init-time.** The map is created by `WorkspaceMapRegistry::acquire`
  on the first `ScopemuxProvider::retrieve` or `code_search` call
  (`crates/opencode-scopemux/src/provider.rs:110-120`,
  `crates/opencode-scopemux/src/supervisor.rs:469-514`), and the initial
  scan/parse runs in the map worker's `build_initial`
  (`supervisor.rs:804`). Nothing prewarms the map when `ort` starts a session.
- **One workspace only.** `discover_supported_files` walks only the single
  workspace root supplied to the map (`supervisor.rs:840-862`), filtered by the
  shared ignore/language policy. There is no configured "relevant repos" input.
- **No collection reuse across restarts.** The map and its search index are
  in-process memory only (no disk cache/persisted derived store). An evicted or
  restarted process rescans the whole workspace. `DEFAULT_TTL` is 30 minutes
  (`supervisor.rs:37`), and `sweep_idle` currently has no production call site.
- **Watcher-only refresh.** Edits are applied through the debounced watcher
  (`FileWatcher`, default debounce 100 ms; `apply_file_batch`,
  `supervisor.rs:877`), with incremental `update_file`/`remove_file` and IR +
  InfoBlock rebuilds. There is no periodic rescan/reconcile tick for events
  missed while not watching or before the watcher attached.
- **Cadence is mostly hard-coded.** Only `OPENCODE_SCOPEMUX_BUILD_TIMEOUT_MS`
  is externally configurable (`BUILD_TIMEOUT_ENV`, `supervisor.rs:46`);
  debounce/TTL are constants and `WorkspaceIntelligenceProfile`
  (`opencode-types/src/workspace_intelligence.rs:91`) has no scan/refresh
  fields.

## Scope

- **Init-time prewarm (when the profile selects ScopeMux).** Start the
  workspace map build in the background once the resolved workspace-intelligence
  profile selects ScopeMux for the active model (server/TUI init for the
  workspace root), before the first prompt. Generic/unmatched profiles do not
  prewarm. Startup stays non-blocking; the existing bounded readiness wait and
  `unknown` fallback remain, and freshness is reported honestly until ready.
- **Relevant repos scanning (explicit config only).** Support an explicit list
  of extra repo roots via `workspaceIntelligence.map.relevantRepos` (relative
  paths resolved against the workspace root, deduplicated, canonicalized; an
  explicit root outside the workspace is allowed). Do not auto-discover repos
  in v1. Keep the existing one-map-per-canonical-root contract: each relevant
  root gets its own registry map/cache/watcher, and the retrieval provider
  acquires and queries the active workspace plus configured roots and merges
  candidates (no cross-root graph edges in this card). Apply the shared ignore
  policy (`EXCLUDED_DIRS`, language predicate) to every root; skip
  unsupported/prose paths with provenance as today.
- **Reuse collections/derived state (persisted derived cache).** Persist the
  derived map/search artifacts per canonical root under the user cache
  directory (`dirs::cache_dir()/opencode/scopemux/maps/<root-key>/`). The cache
  key covers the canonical root, `scopemux-core` pin + embedded query-set
  version, map schema version, and per-file content fingerprint (hash + mtime).
  On startup, a valid cache is loaded and reconciled: unchanged files reused,
  changed/new files parsed incrementally, removed files dropped. A missing,
  corrupt, or version/key-mismatched cache triggers a clean rebuild instead of
  exposing stale state. The core owns derived snapshot serialization/
  rehydration: add a derived-store save/load API in `scopemux-core` (distinct
  from the durable plan-node JSON store in `WI-031`) if none exists, and have
  the supervisor load/validate/write it. Only the derived store is cached;
  durable plan state is not wiped or regenerated and is not stored in this
  cache.
- **Cross-repo scope.** Any required derived snapshot API lands upstream in
  `$HOME/apps/scopemux-core` (in-scope per `invariants/integration-scope.md`);
  bump the pinned revision here with `scripts/bump-scopemux-pin.sh <rev>` and
  verify with `scripts/fetch-scopemux-core.sh --check`.
- **Periodic refresh cadence.** Keep watcher-driven incremental updates as the
  fast path; add a background rescan/reconcile tick using
  `workspaceIntelligence.map.refreshIntervalMs` (default 60000 ms; `0`
  disables). Each tick reconciles missed or out-of-band changes through the same
  incremental path and updates revision/freshness like a normal batch, keeping
  the `SCOPE-009` SLO semantics.
- **Configurable cadence.** Add a validated
  `WorkspaceIntelligenceMapConfig` at `workspaceIntelligence.map` with
  `scanOnInit` (default true), `relevantRepos` (default empty),
  `refreshIntervalMs` (default 60000, `0` disables),
  `debounceMs` (default 100), `idleTtlMs` (default 1800000), and
  `buildTimeoutMs` (default 5000). Keep the existing
  `OPENCODE_SCOPEMUX_BUILD_TIMEOUT_MS` env override precedence so current QA
  scripts keep working. Invalid values are rejected with profile/config
  validation and fall back to defaults.
- **Lifecycle cleanup.** Wire idle sweep and shutdown so per-workspace workers
  and watchers do not leak in the fresh-server-per-workspace model.

## Non-goals

- No new retrieval ranking/keyword algorithm (that is `SCOPE-022`).
- No markdown/prose parsing as code; prose stays grep/generic.
- No cross-machine or distributed map, and no new language grammars.
- No decision-layer work, no task authority, no change to generic fallback or
  activation rules (`invariants/workspace-intelligence.md`,
  `invariants/providers.md`).
- No unbounded startup blocking: init prewarm must not delay prompt readiness
  or wedge a turn.

## Acceptance criteria

- [ ] With a matching ScopeMux profile, `ort` init starts the workspace map
      build without blocking startup, and the first prompt can use the warm map
      when it is ready (bounded wait preserved); generic profiles do not
      prewarm.
- [ ] `workspaceIntelligence.map.relevantRepos` roots are scanned as separate
      registry maps (relative resolved against the workspace root, explicit
      external roots allowed) and queried/merged by the provider;
      excluded/unsupported paths are skipped per the shared policy and
      reported by provenance.
- [ ] The derived map cache is written and reused across restarts for a valid
      key; unchanged files are reused, changed/new files updated incrementally,
      and removed files dropped.
- [ ] Missing, corrupt, or version/key-mismatched cache triggers a clean
      rebuild with no stale state exposed; durable plan state is untouched and
      is not stored in the derived cache.
- [ ] A periodic refresh/reconcile tick runs on `refreshIntervalMs` (default
      60000 ms; `0` disables) and converges changes the watcher missed; the
      periodic run updates freshness/revision like a normal batch.
- [ ] All `workspaceIntelligence.map.*` knobs are validated and configurable;
      `buildTimeoutMs` keeps the existing env override precedence; invalid
      values fall back to documented defaults.
- [ ] Workers/watchers stop cleanly on shutdown; idle sweep is wired; no
      orphaned threads or servers.
- [ ] Any derived snapshot save/load API needed in `scopemux-core` is added
      there, the pin is bumped here, and native provider tests pass on the
      pinned build.
- [ ] Generic fallback, evidence-only authority, and existing ScopeMux
      invariants are unchanged.

## Verification

- Unit/integration tests for config parsing/precedence (including invalid
  values and `refreshIntervalMs=0`), init prewarm (active vs generic profile),
  explicit relevant-root scan (relative + external roots), cache
  round-trip/reuse, cache corruption and version/key-mismatch rebuild,
  missed-event periodic reconcile, sweep/shutdown.
- Targeted Rust checks:
  `cargo test -p opencode-scopemux -p opencode-config -p opencode-session --features native`
  (plus the repo's normal lint/typecheck commands), plus
  `scripts/fetch-scopemux-core.sh --check` and `ort-build`/native bundle
  verification after any core pin bump.
- Manual pre-drive test: start `ort` in a supported workspace, confirm map
  build starts on init and the first text-only prompt logs a ScopeMux response;
  edit a file and confirm freshness updates; exercise periodic tick after a
  missed event.
- Record results on `SCOPE-020` as part of the owner gate.

## Risks

- Startup cost/CPU on large repos: keep the build backgrounded, bounded, and
  cancellable; avoid duplicate work per prompt.
- Stale disk cache: version/hash key and discard derived state on mismatch;
  never let cache reuse bypass freshness/fallback rules.
- Multi-root scope creep: relevant repos must be explicit and governed by the
  same ignore/language policy, not an implicit whole-disk scan.

## Related Items

- `SCOPE-020` - ScopeMux live-usage and owner-QA gate (parent required gate).
- `SCOPE-022` - Candidate core-idea keyword pull (the paired pre-drive test).
- `H-033` - ScopeMux pre-drive scan + keyword pull implementation handoff
  (`handoffs/H-033-scopemux-pre-drive-scan-and-keyword-pull-handoff.md`).
- `SCOPE-017` - persistent map supervisor and watcher-driven incremental updates.
- `SCOPE-015` - persistent workspace map foundation.
- `SCOPE-009` - map freshness and staleness SLOs.
- `SCOPE-019` - wiring the persistent map into retrieval and tool search.
- `FUTURE-PROOFING-015` - capability-profile activation.
- `FUTURE-PROOFING-017` - measure ScopeMux against generic retrieval.
- `BUG-116` - non-blocking initial map build / build timeout behavior.
- `$HOME/apps/scopemux-core` - upstream engine for derived snapshot APIs and
  pin bumps (in-scope per `invariants/integration-scope.md`).

## Implementation / QA evidence — 2026-12-18

- **PR #300** merged to `development` (`ea3fd9f`); core support in
  `cchris-p/scopemux-core#41` merged (`015e7929c403592ca75176fc9888b2f83af8d51b`,
  pinned in this repo via `scripts/bump-scopemux-pin.sh`).
- Delivered: `workspaceIntelligence.map` schema/validation/normalization;
  init-time background prewarm when a ScopeMux profile is active;
  explicit `relevantRepos` roots as separate registry maps merged by provider and
  `WorkspaceSearch`; persisted derived snapshot cache under
  `cache_dir()/opencode/scopemux/maps/<root-key>/` keyed by root + package/query
  key + file fingerprints; periodic reconcile tick; idle sweep on acquire and
  clean shutdown; delete-as-change watcher handling.
- Verification: `SCOPEMUX_CORE_DIR=... cargo test -p opencode-scopemux --features native --lib`
  57 passed; `bash scripts/bump-scopemux-pin.sh 015e7929...` passed pinned check
  + native tests; `cargo fmt --all --check`, workspace check/clippy and CI
  (fmt/check/clippy/test/native Linux/macOS build) all passed.
- Added tests: `derived_cache_is_reused_and_refreshed_on_change`,
  `periodic_refresh_tick_runs_on_configured_cadence`,
  `workspace_search_merges_configured_relevant_repos`, and
  `parses_workspace_intelligence_map_settings`.
- **Owner pre-drive QA pending** on mb1 after production deployment; record
  init prewarm, cache reuse, relevant-root scan, and periodic tick evidence on
  `SCOPE-020`.

## QA evidence — 2026-12-24 (latency still cold on mb1)

- Pre-fix `software-analysis` telemetry (`SCOPE-027`) shows matrillobase1
  retrieval latency p50 ~4.72 s / p95 ~6.02 s, while Jasper (warm local
  launcher) is p50 ~0.16 s / p95 ~0.57 s. The mb1 shape is consistent with a
  cold/lazy map build and confirms the value of init-time prewarm/persisted
  cache.
- This is supporting evidence, not a pass: owner pre-drive QA remains pending.
  The retrieval-quality fixes are `BUG-141` / `SCOPE-028`; display gate
  `BUG-140`; sequencing `H-036`; baseline `SCOPE-027`.
