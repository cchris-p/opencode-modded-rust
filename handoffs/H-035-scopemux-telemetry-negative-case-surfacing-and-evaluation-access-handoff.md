---
id: "H-035"
title: "SCOPE-024..026 ScopeMux telemetry negative-case surfacing and evaluation access - Handoff"
status: "complete"
created: "2026-12-22"
updated: "2026-12-22"
owner: ""
target: "development"
blocked_reason: ""
needs_human: ""
items: ["SCOPE-024", "SCOPE-025", "SCOPE-026"]
---

# SCOPE-024..026 ScopeMux telemetry negative-case surfacing and evaluation access - Handoff

## Objective

Make ORT's existing ScopeMux telemetry sufficient to evaluate ScopeMux on real
usage by closing the negative/silent gaps and giving operators a local read
surface:

1. `SCOPE-024` — complete negative/silent retrieval outcomes on the perf
   `turn` sample: `retrieval_skip_reason`, explicit failure/no-match fallback
   reasons, and preserved `stale_map` + real `freshness` on stale/unknown map
   fallback.
2. `SCOPE-025` — mirror the same provenance labels (including skip/failure) onto
   transcript message metadata so qualitative session review can see why a
   retrieval did not happen.
3. `SCOPE-026` — add a read-only local `debug perf` query/summary surface over
   the existing JSONL store so evaluation and owner QA can filter and aggregate
   retrieval telemetry without waiting on the archive or hand-parsing JSONL.

This handoff does not change retrieval behavior, budgets, activation, or
fallback policy, and does not add a new telemetry system or schema version.

## Included Board Items

- `SCOPE-024` — Surface negative and silent retrieval outcomes in performance telemetry
- `SCOPE-025` — Record negative and skipped retrieval provenance on transcript messages
- `SCOPE-026` — Add a local read-only performance telemetry query surface for ScopeMux evaluation

## Why This Composition

- All three exist to answer one question: when ScopeMux was active but helped
  nothing (skipped, failed, stale, or returned zero candidates), can we see it
  and measure it?
- `SCOPE-024` and `SCOPE-025` are tightly coupled: they read the same local
  retrieval outcome in `create_user_message_with_retrieval`
  (`crates/opencode-session/src/prompt.rs`) and must share one label vocabulary
  (`no_objective`, `no_seeds`, `stale_map`, `no_matches`,
  `provider_unavailable`, freshness labels). Splitting them would duplicate the
  helper logic and create merge churn in the same block.
- `SCOPE-026` is a separate, independently reviewable read surface (CLI +
  `opencode-util` reader). It consumes the fields from `SCOPE-024` and the
  session correlation key that `SCOPE-025` mirrors into transcripts, so it must
  land after them.
- Out of scope here (separate tracks): full outcome-join data flywheel
  (`SCOPE-008`), owner live-usage sign-off (`SCOPE-020`), the measurement
  program itself (`FUTURE-PROOFING-017`), and the standards-owned archive
  ingest/query (`STD-246`).

## Dependency Order

1. **`SCOPE-024` + `SCOPE-025` first (one PR).** Explicit dependency of
   `SCOPE-026` on the new `retrieval_skip_reason` field and the corrected
   `fallback_reason`/`freshness` labels. Inferred dependency of `SCOPE-025` on
   `SCOPE-024`: both must emit identical labels or transcript and telemetry
   will disagree on the same turn.
2. **`SCOPE-026` second (separate PR).** Inferred dependency: its filters and
   summary keys target the fields added/corrected by `SCOPE-024`; building it
   against pre-`SCOPE-024` labels would enumerate dead label values.

## PR Plan

| PR | Board Items | Branch | Why this grouping | Merge rule |
| --- | --- | --- | --- | --- |
| PR 1 | `SCOPE-024`, `SCOPE-025` | `feature/SCOPE-024-025-retrieval-negative-case-telemetry-and-metadata` | Same `prompt.rs` retrieval-outcome block and shared label vocabulary; one coherent emit+surface change with small review scope | Merge into `development` after tests green; prerequisite for PR 2 |
| PR 2 | `SCOPE-026` | `feature/SCOPE-026-local-perf-telemetry-query` | Independent CLI + `opencode-util` reader codepath; consumes PR 1 fields | Stack on PR 1 or rebase onto `development` after PR 1 merges; never merge before PR 1 |

Every PR title/body must name the covered board item IDs explicitly (PR 1 must
list both `SCOPE-024` and `SCOPE-025`).

## Merge Target

All implementation PRs in this handoff target `development`.
The purpose is to land dev work there so QA and testing happen on
`development`. This handoff does not define production deployment to `main`.

## Merge Strategy

- Merge PR 1 (`SCOPE-024` + `SCOPE-025`) into `development` as soon as its
  checks are green and local verification is recorded on both cards.
- PR 2 (`SCOPE-026`) depends on PR 1. It may be developed in parallel in its
  own worktree against the planned additive fields, but it may only merge into
  `development` after PR 1 is merged (or be stacked on PR 1's branch and
  rebased onto `development` after PR 1 lands).
- These PRs do not need to wait for each other as a batch beyond the PR 1 →
  PR 2 order; do not hold PR 1 for PR 2.
- Do not include `SCOPE-023`, `SCOPE-020`, or `SCOPE-008` changes in these PRs.

## Required Reading and Constraints

- `AGENTS.md` — ScopeMux PR flows in this repository must use a separate git
  worktree. Do not implement ScopeMux changes in the main checkout.
- `invariants/workspace-intelligence.md`, `invariants/providers.md`,
  `invariants/integration-scope.md`, `invariants/retrieval.md`.
- `wiki/agent-evaluation-strategy.md` ("Continuous performance telemetry"),
  `wiki/workspace-intelligence.md` ("Data and provenance").
- `SCOPE-024`, `SCOPE-025`, `SCOPE-026` cards in full; `SCOPE-023` for the
  existing telemetry contract.
- Non-negotiable invariants:
  - ScopeMux stays optional and evidence-only; no retrieval behavior, activation,
    or fallback policy changes.
  - Perf samples remain text-free: no prompt/response text, candidate paths,
    snippets, code, or provider error strings. Labels/counts/timings only.
  - `PERF_SCHEMA_VERSION` stays `1`; all changes are additive optional fields.
  - Kill switch (`OPENCODE_PERF_TELEMETRY=0` / `perfTelemetry.enabled=false`)
    and bounded non-blocking writer remain unchanged.
  - `STD-246` owns archive ingest/query; ORT must not write into the archive.
  - The new CLI surface is read-only: no writes, no network, no archive access.

## Key Code References

- `crates/opencode-util/src/perf.rs` — `RetrievalPerf` (`:55-95`), `PerfSample`
  retrieval fields (`:413-431`), `store_path` (`:478-490`).
- `crates/opencode-session/src/prompt.rs` — retrieval decision and
  `RetrievalPerf` construction (`:451-535`), response metadata writes
  (`:623-686`), fallback label helper (`:48-62`).
- `crates/opencode-session/src/retrieval.rs` — stale/unknown fallback
  (`map_response_needs_generic_fallback` `:238`, `retrieve_from_provider`
  `:379-420`).
- `crates/opencode-types/src/retrieval.rs` — `RetrievalFallbackReason` (`:207-216`;
  `StaleMap` and `NoMatches` exist but are never emitted today).
- `crates/opencode-cli/src/main.rs` — `DebugCommands` enum and debug handler
  (`:496+`, `:5930+`).
- `docs/opencode-cli.md`, `wiki/agent-evaluation-strategy.md`,
  `wiki/workspace-intelligence.md`.

## QA Notes

QA happens on `development` after each PR merges; run `ort-build` before `ort`
so the freshly started server runs the new binary.

After PR 1 (`SCOPE-024` + `SCOPE-025`):

- Unit tests: `cargo test -p opencode-util --lib perf`,
  `cargo test -p opencode-session --lib retrieval`,
  `cargo test -p opencode-session --lib prompt`; repo CI gates
  (`cargo fmt --all --check`, `cargo clippy`) pass.
- Emit verification: with a matching ScopeMux profile, confirm:
  - no-objective text-only prompt emits `retrieval_activated=false` with
    `retrieval_skip_reason=no_objective` (and profile/budget) on the `turn`
    sample and the same skip metadata on the user message;
  - a failed retrieval emits `retrieval_provider=none`,
    `retrieval_fallback_reason=provider_unavailable`;
  - stale/unknown map fallback emits `retrieval_fallback_reason=stale_map` and
    `retrieval_freshness=stale|unknown`;
  - zero-candidate response emits `retrieval_fallback_reason=no_matches`;
  - no-profile turns emit no `retrieval_*` fields/metadata;
  - serialized perf sample and message metadata contain no prompt/response
    text, snippets, code, or candidate paths beyond the existing
    `retrieval_candidates` message-metadata behavior.
- Kill switch still suppresses emission (`OPENCODE_PERF_TELEMETRY=0`).

After PR 2 (`SCOPE-026`):

- `opencode-modded-rust debug perf` works with default path,
  `OPENCODE_PERF_TELEMETRY_PATH`, and `--path`; missing file returns a
  zero-sample summary with exit 0; malformed/truncated lines are counted and
  skipped without panic.
- Exercise `--format summary|json|jsonl`, each filter (`--session`,
  `--provider`, `--activated`, `--fallback-reason`, `--skip-reason`,
  `--freshness`, `--profile`, `--representation`, `--record-type`, `--since`),
  and confirm nearest-rank percentiles/counts on synthetic fixtures.
- Run `debug perf --session <ses_id>` against a local session and compare the
  counts with the same session's transcript `retrieval_*` message metadata.
- Confirm no writes to the JSONL file (mtime/content unchanged), no network
  access, and no transcript/SQLite reads.

Cross-PR coordination: PR 2's QA needs real local samples that include the new
PR 1 labels; either generate them after PR 1 is deployed to `development` or
use a synthetic fixture that matches the PR 1 contract.

## External Dependencies (not in this handoff)

- **Standards `STD-246`** (`~/standards/boards/todo/Ingest SCOPE-023 retrieval
  telemetry and expose retrieval provenance in the archive.md`, `todo`): its
  current scope covers the `SCOPE-023` fields and existing message metadata. It
  must be extended by the standards repo to ingest `retrieval_skip_reason` and
  the corrected negative-case labels/freshness, and to expose the new transcript
  metadata. ORT never writes into the archive; do not implement archive changes
  in these PRs.
- **`SCOPE-008`** (full retrieval provenance/outcome data contract) remains a
  separate, broader track. This handoff makes the local emit/surface usable by
  that card and by `FUTURE-PROOFING-017`.
- **`SCOPE-020`** (owner live-usage/QA gate) and **`FUTURE-PROOFING-017`**
  (ScopeMux measurement and keep/expand/retire) remain open and are not closed
  or advanced by these PRs.
- **`SCOPE-023`** is already in `qa`; do not modify or close it here.

## Branch Cleanup

After PR 1 and PR 2 are merged into `development`, delete only the branches
created for this handoff work:

- Local: `feature/SCOPE-024-025-retrieval-negative-case-telemetry-and-metadata`,
  `feature/SCOPE-026-local-perf-telemetry-query` (and any stacked/rebased
  equivalent created for PR 2).
- Remote: the same branch names if pushed.
- Do not delete branches for still-open PRs or any unrelated local/remote
  branches.
- Cleanup order: PR 1 branch can be deleted after PR 1 merges; PR 2 branch
  after PR 2 merges (do not delete the PR 2 branch while its PR is stacked/open).

## Execution Sequence

1. Read `AGENTS.md`, the three cards, the required invariants and wiki docs,
   and confirm the current `development` base. Create a separate git worktree
   for ScopeMux PR work per `AGENTS.md`.
2. Implement PR 1 covering `SCOPE-024` + `SCOPE-025` in `opencode-util` and
   `opencode-session`: additive `retrieval_skip_reason`, failed/empty retrieval
   reasons, `stale_map` + freshness preservation, shared label helper, message
   metadata parity, tests, and wiki updates.
3. Run `cargo fmt --all --check`, `cargo clippy`, and the relevant tests; fix
   failures. Open the PR to `development` referencing `SCOPE-024` and
   `SCOPE-025` explicitly; record verification evidence on both cards; merge
   when green.
4. Implement PR 2 covering `SCOPE-026` on top of the updated `development`
   (or a branch stacked on PR 1, rebased after PR 1 merges): read-only reader in
   `opencode-util`, `debug perf` CLI in `opencode-cli`, tests, and docs.
5. Run formatting/clippy/tests and the CLI smoke checks; open the PR to
   `development` referencing `SCOPE-026`; record evidence on the card; merge.
6. Clean up only the handoff branches locally and remotely; record QA results
   on the cards. Leave `SCOPE-023`, `SCOPE-020`, `SCOPE-008`, and
   `FUTURE-PROOFING-017` in their current lanes, and flag the `STD-246`
   extension to the standards-owning workflow.

## Completion — 2026-12-22

- PR #311 merged `SCOPE-024` + `SCOPE-025` into `development` (`79f526d`);
  required CI checks passed.
- PR #312 merged `SCOPE-026` into `development` (`863e8ce`); required CI checks
  passed.
- All three cards moved to `qa` on `development`; post-merge QA remains there.
- Temporary worktrees and handoff branches cleaned up after merge.
- Standards-owned `STD-246` remains the external archive ingest/query follow-up;
  `SCOPE-020` (owner live-usage gate) and `SCOPE-008` remain untouched.

## Deployment and QA — 2026-12-22

- Release PR #313 (`development -> main`) merged at `8f434a1`; immutable
  `v0.1.27` published with all assets/checksums/manifest
  (`scopemux_pin=015e7929c403592ca75176fc9888b2f83af8d51b`,
  `queries_key=73aa2ff86776cc85`). The `Release` workflow's `macos-15` job was
  cancelled by hosted capacity; `build (macos-oizg fallback)` and `publish`
  succeeded (INFRA-018).
- Fleet deploy report `standards-deploy-ort-20261222T152715Z.tsv`: active
  reachable machines `jasper`, `webapps`, `matrillobase1`, `matrillosub1`,
  `j8rsxy` verified at `8f434a1`; `matrillosub2`, `xp-farmer`, `panda-express`
  unreachable/skipped; inactive `webappssub1`, `webappssub2`, `moldavite`
  skipped. Deploy state is `v0.1.27 8f434a1`.
- PR #297 was resolved against current `development` (preserving merged
  BUG-120 activation, SCOPE-024/025 telemetry, SCOPE-026 perf reader, and core
  keyword pull) and merged at `9badf86`; it carries the candidate
  dedupe/rank/cap/snippet refinement and is **not** part of `v0.1.27`.
- Merged-development QA passed for `SCOPE-024`, `SCOPE-025`, `SCOPE-026`, and
  `BUG-129`; all four cards are in `done` with QA reports. `BUG-129` was also
  verified on `matrillosub1` after restarting both ORT TUI/server instances on
  `v0.1.27` (stuck plugin-host PIDs reaped; OpenAI/Codex OAuth `gpt-6-astra`
  turn completed with `finish=stop`, `error=null`).

## Next Agent Instructions

**Current state:** `development` is clean and synced at `9badf86` (includes PRs
#311/#312/#314 and #297); `main` is at `8f434a1` (`v0.1.27`, released and
deployed). `SCOPE-024`, `SCOPE-025`, `SCOPE-026`, and `BUG-129` are in `done`
with recorded QA. `H-035` is complete.

**Start here:** no remaining work for `H-035`. Next work is outside this
handoff: `SCOPE-020` owner live-usage/QA gate (remains `todo`, owner-gated),
standards-owned `STD-246` archive ingest/query follow-up, and `FEAT-037` live
TUI QA on its card.

**Verify:** `opencode-modded-rust version` on active machines should report
`0.1.27`; `opencode-modded-rust debug perf` is read-only over the local JSONL
store; deploy state/report on `matrillobase1` is
`v0.1.27 8f434a1` / `standards-deploy-ort-20261222T152715Z.tsv`.

**Known issues:** the `Native artifacts` preview workflow's macOS job remains
subject to hosted runner capacity; the `v0.1.27` release workflow conclusion is
`failure` only because `macos-15` was cancelled, while the self-hosted fallback
and `publish` succeeded. PR #297 landed after the release and will ship in the
next stable release.

**Gates:** `SCOPE-020` owner live-usage/QA gate remains in effect and blocks
`DECISION-*`; standards `STD-246` archive ingest/query remains external;
`FEAT-037` live TUI QA remains pending on its card.

**Do not:** treat `SCOPE-020` as passed or start `DECISION-*`; write to `main`
directly.

**References:** `boards/done/` cards `SCOPE-024..026`, `BUG-129`, `BUG-120`;
PRs #311/#312/#313/#314/#297; release `v0.1.27`; deploy report
`standards-deploy-ort-20261222T152715Z.tsv`; `wiki/agent-evaluation-strategy.md`,
`docs/opencode-cli.md`, `docs/release-deployment.md`, `STD-246` (standards).
