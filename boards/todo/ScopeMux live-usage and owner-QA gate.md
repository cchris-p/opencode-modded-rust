---
id: "SCOPE-020"
title: "ScopeMux live-usage and owner-QA gate"
priority: "P1"
type: "chore"
area: "SCOPE"
spec: "wiki/workspace-intelligence.md"
status: "todo"
created: "2026-12-06"
updated: "2026-12-18"
attention: "Owner-only gate: live ScopeMux usage + explicit owner QA sign-off; also blocks all DECISION-* implementation until passed"
---

# ScopeMux live-usage and owner-QA gate

## Summary

Final acceptance gate for ScopeMux (the Workspace Intelligence Protocol provider).
ScopeMux is optional and evidence-only, so it must be proven in **real daily use**
and signed off by the owner before the decision layer builds on it.

This card **blocks all `DECISION-*` implementation**. It is also the upstream
dependency for `DECISION-019` (DECISION-CONFIRMATION).

## Rule (owner, 2026-12-06)

- While this card is open, no `DECISION-*` implementation starts.
- If this story **passes**, **all ScopeMux cards move to `done`** (the open set
  listed below), and `DECISION-019` unblocks.
- Passing this card does **not** close `DECISION-*` cards or generic
  `FUTURE-PROOFING-*` cards; those have their own gates.

## Why this exists

ScopeMux is the first real consumer of the Workspace Intelligence Protocol and
sits under the decision layer. Building the decision substrate before ScopeMux is
validated live would stack unproven assumptions. This gate converts "it is
implemented and unit-tested" into "it actually helps in the daily driver".

## Scope

- Owner runs ORT as the real daily driver for a meaningful window with the
  ScopeMux / workspace-intelligence capability profile active.
- QA covers text-only workspace prompts (no `@file` seed) as well as
  file-seeded prompts: a matching ScopeMux profile must drive retrieval from the
  prompt/task objective without requiring attachments (`BUG-120`).
- Before driving with ScopeMux, the owner tests two required precondition
  items: `SCOPE-021` (init-time workspace scan, collection reuse, refresh
  cadence) and `SCOPE-022` (candidate core-idea keyword pull). Both are
  required gates for this card; the `(2)` quality test blocks the path forward
  and is not optional.
- Deterministic checks green: `scripts/qa/ort-qa.sh all` plus any ScopeMux
  self-QA (`scopemux-self-qa` skill).
- Quality/latency/cost acceptable vs the generic provider; no wedges, no
  regressions, no orphaned servers.

## Pass criteria

- [ ] Live daily-driver usage recorded (window, sessions, what it helped).
- [ ] `scripts/qa/ort-qa.sh all` green on the shipped artifact.
- [ ] No regression: sessions do not wedge/hang; retrieval quality acceptable;
      latency/cost acceptable.
- [ ] `SCOPE-021` pre-drive test passes (init-time scan, collection reuse,
      refresh cadence).
- [ ] `SCOPE-022` pre-drive quality test passes (core-idea keyword pull
      acceptable vs grep/generic on text-only prompts).
- [ ] Owner explicit sign-off recorded on this card.

## On pass (cascade)

Move each open ScopeMux-scoped card to `done` (record the pass + date on each):

- `SCOPE-007` - Subagent-scoped workspace intelligence and per-subagent budgets
- `SCOPE-008` - Feed retrieval provenance and map outcomes into the data flywheel
- `SCOPE-011` - Add out-of-process Workspace Intelligence Protocol transport
- `SCOPE-015` - Persistent workspace map foundation
- `FUTURE-PROOFING-014` - Define the WIP contract and capability negotiation
- `FUTURE-PROOFING-015` - Replace hardcoded Qwen-only ScopeMux activation with capability-profile policy
- `FUTURE-PROOFING-016` - Package the native workspace-intelligence provider as an artifact
- `FUTURE-PROOFING-017` - Measure ScopeMux against generic retrieval; keep-expand-retire criteria
- `SCOPE-021` - Init-time workspace scan and refresh cadence (required pre-drive gate)
- `SCOPE-022` - Candidate core-idea keyword pull (required pre-drive gate)

Out of scope for the cascade (do not auto-close): `DECISION-*`,
`FUTURE-PROOFING-001`/`013` program epics, and any card that merely mentions
`scopemux` for build steps (e.g. `BUG-*`/`INFRA-*`).

## Dependencies

- Blocks: all `DECISION-*` implementation; `DECISION-019` (DECISION-CONFIRMATION).
- Blocked by: `SCOPE-021`, `SCOPE-022` (owner pre-drive tests; required gates).
  This remains the root gate for `DECISION-*`.

## Verification

- Record the QA command output and the live-usage evidence on this card.
- On pass, the cascade moves are explicit `bd` actions with this card as the
  reference; no other disposition changes.

## Related

- `SCOPE-005`, `SCOPE-019`, `SCOPE-018` (done ScopeMux foundations)
- `SCOPE-021` - Init-time workspace scan and refresh cadence (created 2026-12-18; required gate)
- `SCOPE-022` - Candidate core-idea keyword pull (created 2026-12-18; required gate)
- `H-033` - ScopeMux pre-drive scan + keyword pull implementation handoff
- `FUTURE-PROOFING-013` (Workspace Intelligence Protocol program)
- `DECISION-019` (DECISION-CONFIRMATION)
- `wiki/workspace-intelligence.md`, `invariants/workspace-intelligence.md`

## Work note — 2026-12-16 (wrap-up before OIZG handoff)

- H-032 (BUG-116 + BUG-112) stopped before implementation; no QA pass yet, so
  this card stays in `todo` and remains owner-gated.
- BUG-116 (non-blocking map build + `vendor` exclusion) and BUG-112 (native
  core log flood + untracked-memory warning + bounded server stderr) still block
  a clean ScopeMux pass. Investigation findings and next steps are recorded on
  both cards and in `handoffs/H-032-scopemux-map-build-stall-handoff.md`.

## Work note — 2026-12-16 (H-032 QA evidence; still owner-gated)

- `BUG-116` (PR #283, `dc162fe`) and `BUG-112` (PR #282, `38fc29d`) are
  implemented and merged to `development`; both moved to `qa` with QA evidence.
- Merged-development QA on packaged release `opencode-modded-rust` (core pin
  `b116e1e876088958128b07d23f3822ae7a8b1f5c`): ScopeMux ready path logged
  `retrieval provider selected provider=scopemux profile="deepseek-experiment"
  representation=Search candidates=18 budget=400 fallback_reason="none"` and
  produced an assistant reply; forced bounded timeout logged `provider=generic
  ... fallback_reason="provider_unavailable"` and also produced an assistant
  reply; stderr log 4.8–5.1 KB with zero core debug/warning spam; vendor tree
  excluded from map discovery (map file count 1 in unit test).
- This card remains **todo and owner-gated**: it still requires owner live
  daily-driver usage, `scripts/qa/ort-qa.sh all` on the shipped artifact,
  and explicit owner sign-off. Do not cascade ScopeMux or `DECISION-*` cards
  until that owner pass is recorded.

## Work note — 2026-12-17 (owner live QA — no-attachment retrieval gap)

- Owner live QA in session `ses_a4ff4326c6f54cff9becd69058e85b2f`
  (`/home/matrillo/apps/c-cpp-projects`, `sail/Qwen/Qwen3.6-35B-A3B`,
  `qwen-sail-experiment`) found ScopeMux does not run for a text-only prompt:
  no `@file` turn produced no retrieval metadata and the model reported it
  lacked the header/main-file context.
- The earlier `@account.c` turn did log `retrieval_provider=scopemux` (20
  candidates, all the already-attached `account.c`), but the answer was
  grounded in the inlined `@file` plus a `read` tool call, so it did not show
  ScopeMux adding context.
- Filed `BUG-120` for the no-attachment retrieval gap. This card remains
  owner-gated; live-usefulness pass needs either text-only retrieval or an
  explicit owner decision that ScopeMux is file-seeded only.

## Work note — 2026-12-17 (agent self-QA prep; owner gate still open)

- Full evidence: `work-logs/2026-12-17-scope-020-self-qa.md`.
- **`ort-qa.sh all` on shipped artifact:** PASS (16 PASS lines) against stable
  `v0.1.21` (`~/.local/share/ort/bin/current/opencode-modded-rust`, sha256
  `9b17eecd...`); all interrupt, queue, pause, TUI-settings, thinking, and mouse
  checks passed.
- **ScopeMux self-QA:** PASS on the working-tree build
  (`target/debug/opencode-modded-rust`, v0.1.21 + Sail flex/background support
  since merged as `8a57579` / PR #290 / `BUG-119`, sha256 `a43d4770...`):
  - positive: `provider=scopemux profile="qwen-sail-experiment" candidates=20
    budget=400 fallback_reason="none"` with `sail/Qwen/Qwen3.6-35B-A3B` on
    `@sample.rs` (session `ses_79014337ab314a2da9b1cae7ec5558cb`, PASS);
  - generic: non-matching `opencode-go/deepseek-v4.1-flash` observed
    `provider=generic profile="none" candidates=0 fallback_reason="no_matches"`
    (PASS).
  - QA harness fixes made to run the check (unset leaked `OPENCODE_CONFIG_DIR`/
    `OPENCODE_CONFIG_FILE`/`OPENCODE_CONFIG` in `scripts/scopemux-qa-server.sh`;
    read `/config` and require `candidates > 0` only for scopemux in
    `scripts/scopemux-qa-check.sh`) resolved in PR #293 (`5089f75`).
  - `ort-sail` launcher/docs/profile committed in standards `development` as
    `6d82b53` (STD-234 addendum).
  - Both QA servers stopped; no orphans; local daily-driver sessions untouched.
- **Still owner-only:** live daily-driver usage window with the ScopeMux profile
  active, recorded window/sessions/help, no wedges/orphans, acceptable
  quality/latency/cost, and explicit owner sign-off. Do not move this card to
  `done` until that is recorded.

## Work note — 2026-12-18 (pre-drive test gate mapping)

- Owner added two pre-drive test items to the ScopeMux path: (1) init-time
  scan/refresh cadence and (2) candidate core-idea keyword pull.
- Created `SCOPE-021` (init-time workspace scan and refresh cadence) and
  `SCOPE-022` (candidate core-idea keyword pull, recording the full design
  response) in `todo` and mapped both to this gate as required prerequisites.
- The `(2)` quality test blocks the path forward and is intentionally part of
  the main gate, not a separate optional test.
- `SCOPE-022` scopes v1 to deterministic lexical keyword postings inside the
  existing map search index (no embeddings/LLM layer; grep remains fallback).
- This card remains owner-gated and `todo`; `SCOPE-021` and `SCOPE-022` must
  pass before a ScopeMux pass is recorded.

## Work note — 2026-12-18 (pre-drive implementation merged to development)

- `PR #300` (`ea3fd9f`, merge of `9379d79`) implements `SCOPE-021` and
  `SCOPE-022` and is merged to `development`; core changes merged as
  `cchris-p/scopemux-core#41` (`015e792`, pinned here).
- Both cards moved to `qa` with evidence; CI (fmt/check/clippy/test/native
  Linux/macOS build) passed, 57 native scopemux tests passed, core C example
  tests passed in Docker.
- `SCOPE-021` delivers init prewarm, `workspaceIntelligence.map` config,
  explicit relevant-repo maps, persisted derived snapshot cache, periodic
  reconcile tick and lifecycle cleanup.
- `SCOPE-022` delivers core keyword postings/IDF ranking, required top-8
  per-block core-idea keywords, matched-term provenance and single-query
  provider search.
- **Remaining:** production deploy `development -> main` for mb1, then owner
  pre-drive tests for both cards and owner live-usage/sign-off on this card.
  This card remains `todo`/owner-gated and must not move to `done` yet.

## Work note — 2026-12-19 (v0.1.23 released + fleet deployed; owner QA ready)

- Release PR #302 (`development -> main`) merged at `204c3ff`; immutable
  `v0.1.23` published (manifest commit `204c3ff`, version `0.1.23`,
  `scopemux_pin=015e7929c403592ca75176fc9888b2f83af8d51b`, queries key
  `73aa2ff86776cc85`).
- Release workflow run `50474286545`: Linux + macOS builds and publish
  succeeded; all release assets/checksums/sidecars present.
- Deploy poller report `standards-deploy-ort-20261219T102003Z.tsv`: all active
  reachable machines verified at `204c3ff`, including `matrillobase1` (mb1) and
  canary `jasper`; `matrillosub2` and `panda-express` remain active but
  unreachable/skipped.
- Owner pre-drive QA for `SCOPE-021`/`SCOPE-022` is now unblocked on mb1
  (`v0.1.23`). Record results here; this card remains open/owner-gated until
  live daily-driver usage and explicit sign-off.

## Work note — 2026-12-20 (v0.1.24 released + fleet deployed)

- Release PR #304 (`development -> main`) merged at `efa5855`; immutable
  `v0.1.24` published with all assets/checksums/manifest
  (`scopemux_pin=015e7929c403592ca75176fc9888b2f83af8d51b`,
  `queries_key=73aa2ff86776cc85`). Includes `BUG-124` top-level permission
  config fix (`147bc05`) and its live QA regression check (PR #303).
- Release workflow run `50591384333` succeeded (Linux + macOS publish).
- Fleet deploy report `standards-deploy-ort-20261220T064007Z.tsv`: `jasper`,
  `webapps`, `matrillobase1`, `matrillosub1`, `j8rsxy` verified at `efa5855`;
  inactive/unreachable machines reported/skipped as before. Owner pre-drive QA
  for `SCOPE-021`/`SCOPE-022` remains open on this card.

## Work note — 2026-12-20 (v0.1.25 released + fleet deployed)

- Release PR #306 (`development -> main`) merged at `fa20a87`; immutable
  `v0.1.25` published at
  https://github.com/cchris-p/opencode-modded-rust/releases/tag/v0.1.25
  with all assets/checksums/manifest (`scopemux_pin=015e7929c403592ca75176fc9888b2f83af8d51b`,
  `queries_key=73aa2ff86776cc85`). Includes `SCOPE-023` retrieval telemetry
  dimensions (`PR #305`) and workspace-intelligence Qwen4 docs (`251605e`).
- Release workflow run `50680240676` succeeded (Linux + macOS publish).
- Fleet deploy report `standards-deploy-ort-20261220T212503Z.tsv`: `jasper`,
  `webapps`, `matrillobase1`, `matrillosub1`, `j8rsxy` verified at `fa20a87`;
  inactive/unreachable machines reported/skipped as before. `matrillobase1`
  confirmed at `opencode-modded-rust 0.1.25`.
- Owner pre-drive QA for `SCOPE-021`/`SCOPE-022` and owner live-usage QA for
  `SCOPE-020` remain open on this card.

## Work note — 2026-12-22 (v0.1.27 released + fleet deployed; SCOPE-024..026/BUG-129 QA)

- Release PR #313 (`development -> main`) merged; immutable `v0.1.27` published
  at `8f434a1` with all assets/checksums/manifest
  (`scopemux_pin=015e7929c403592ca75176fc9888b2f83af8d51b`,
  `queries_key=73aa2ff86776cc85`). Fleet deploy report
  `standards-deploy-ort-20261222T152715Z.tsv`: `jasper`, `webapps`,
  `matrillobase1`, `matrillosub1`, `j8rsxy` verified at `8f434a1`;
  `matrillosub2`, `xp-farmer`, `panda-express` unreachable/skipped; inactive
  `webappssub1`, `webappssub2`, `moldavite` skipped.
- Merged-development QA passed for `SCOPE-024`, `SCOPE-025`, `SCOPE-026`, and
  `BUG-129`; cards promoted `qa -> done` with recorded evidence. PR #297
  (ScopeMux candidate refinement) merged into `development` (`9badf86`) after
  the release, so it is not in `v0.1.27`.
- Owner live-usage QA for `SCOPE-020` remains open; this card stays `todo` and
  owner-gated.

## Work note — 2026-12-24 (live usage evidence is negative; gate remains open)

- Live Qwen usage in `software-analysis` on matrillobase1 (via OIZG) and Jasper
  was analyzed from deployed telemetry and transcripts: `SCOPE-027`.
- ScopeMux activated (`qwen-ollama-experiment`, `search`, `fresh`) and fallback
  worked, but injected candidates were dominated by one stale TGT-0005 file
  repeated 14x, with empty paths and stopword matches; the model read none of
  the pulled candidates and had to dismiss one as unrelated.
- This is **not** a pass of the owner quality gate. Keep `SCOPE-020` in `todo`;
  the quality/latency/cost criteria are not met on this workload. The display
  opacity is tracked by `BUG-140`; the quality fixes by `BUG-141`, `SCOPE-028`,
  and `BUG-142`/`SCOPE-029`; sequencing in `H-036`; delayed re-evaluation in
  `EVAL-011` (hold).
- Owner live-usage QA remains open; do not cascade ScopeMux or `DECISION-*`
  cards.
