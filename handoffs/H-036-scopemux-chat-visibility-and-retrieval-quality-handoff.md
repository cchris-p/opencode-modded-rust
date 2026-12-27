---
id: "H-036"
title: "ScopeMux chat visibility and retrieval-quality fixes - Handoff"
status: "ready"
created: "2026-12-24"
updated: "2026-12-24"
owner: ""
target: "development"
blocked_reason: "BUG-140 (chat display) is the first gate; do not start BUG-141, SCOPE-028, BUG-142, or SCOPE-029 until it lands."
needs_human: ""
items: ["BUG-140", "BUG-141", "SCOPE-028", "BUG-142", "SCOPE-029", "SCOPE-027", "EVAL-011"]
---

# ScopeMux chat visibility and retrieval-quality fixes - Handoff

## Objective

Make ScopeMux observable in the chat, then fix the retrieval-quality and
telemetry defects exposed by the 2026-12-24 `software-analysis` / Qwen analysis,
without expanding ScopeMux or making the formal keep/expand/retire decision yet.
After the fixes and several weeks of usage, re-run the same study and only then
decide whether to keep, expand, or retire.

## Why the display gate comes first

The owner cannot currently tell from the chat what ScopeMux pulled, how many
distinct files/blocks it used, whether the result was fresh and within budget,
or what the model did with it. The raw `<system-reminder>` wall is noisy and
occasionally misleading. Without a truthful compact display:

- the quality fixes cannot be evaluated in normal use;
- the delayed re-evaluation would repeat the same blind spot;
- the owner would be asked to trust changes they cannot see.

Therefore `BUG-140` lands first and is the visibility gate for every other
implementation item in this handoff. It is display-only and must not change
retrieval semantics.

## Execution model (owner decision, 2026-12-24)

- Every implementation card runs in its own temporary git worktree under
  `$OPENCODE_WORKTREE_ROOT/opencode-modded-rust/<branch>` using the `worktree`
  argument of the board-item-to-pr workflow. Do not stack multiple cards into
  one checkout.
- One card = one branch = one PR targeting `development`.
- As soon as the PR is created and local verification passes, merge it into
  `development`; do not leave it open for branch QA.
- QA runs on the merged `development` build, never on a fix/PR branch.
- After merge, move the card to `qa` with a concise "merged, awaiting owner
  testing" note. Keep it in `qa`; do not promote to `done` in this handoff.
- Remove the temporary worktree before finishing, delete the merged branch, and
  return the main checkout to a synchronized `development`.
- Never merge to `main`.

## Gate order

Do not skip ahead. One card = one branch/PR, merged to `development`, with QA on
the merged `development` build.

1. **BUG-140 — chat display (gate).**
   Compact ScopeMux summary in the transcript; raw evidence behind an explicit
   debug action; no model-facing retrieval change yet.
2. **BUG-141 — candidate dedupe and empty-path removal.**
   Deduplicate by normalized path/block before budget, injection, metadata, and
   counts; drop empty/non-path candidates.
3. **SCOPE-028 — relevance gate, stopword-aware matching, task-class
   activation.**
   Suppress weak/duplicate-only results with `no_matches` and no injection;
   remove stopword/short/numeric matches from scoring; stop auto-activating
   code-map retrieval on prose/analysis workspaces or task classes where the
   relevant artifacts are boards/handoffs.
4. **BUG-142 — telemetry integrity.**
   One turn = one sample; resolve endpoint locality from the base URL, not the
   provider id.
5. **SCOPE-029 — measurement joins.**
   Candidate unique/duplicate/empty counts, gate result, tool-use counts,
   candidate-used count, and a truthful task/board outcome join, with
   `STD-246` for archive exposure.
6. **SCOPE-027 — update the analysis record** with post-fix evidence after
   phases 1-5, keeping the pre-fix baseline intact.
7. **EVAL-011 — delayed re-evaluation (hold).**
   Release only on explicit owner direction after several weeks of post-fix
   `software-analysis` / Qwen usage. It drives the formal
   `FUTURE-PROOFING-017` decision.

`BUG-141`, `SCOPE-028`, `BUG-142`, and `SCOPE-029` are currently in `hold` with
this gate. Promote each only when the previous phase is merged and verified.

## Included items

| Item | Lane now | Role |
|---|---|---|
| `BUG-140` | todo | Display visibility gate; must land first |
| `BUG-141` | hold | Deduplicate candidates and drop empty paths |
| `SCOPE-028` | hold | Relevance gate, stopword-aware matching, task-class activation |
| `BUG-142` | hold | One sample per turn; correct endpoint locality |
| `SCOPE-029` | hold | Candidate-quality, tool-use, and task-outcome telemetry joins |
| `SCOPE-027` | qa | Pre-fix analysis record; update with post-fix evidence |
| `EVAL-011` | hold | Delayed same-study re-evaluation and keep/expand/retire decision |

## Implementation notes and file ownership

### BUG-140 — chat display

- Model-facing text: `crates/opencode-session/src/retrieval.rs`
  (`retrieval_context_reminder`).
- Injection/metadata: `crates/opencode-session/src/prompt.rs`
  (`retrieval_*` metadata).
- Rendering: `crates/opencode-tui/src/components/session_message.rs`
  (currently only `is_instruction_reminder` is hidden) and the TUI message
  context/model.
- Prefer structured `retrieval_*` metadata over re-parsing the reminder; keep a
  parse fallback for old persisted messages.
- Add a raw evidence escape hatch (debug action/command). Do not change the
  model-facing reminder in this card.
- Presentation must collapse duplicates/empties defensively even before
  `BUG-141` lands, and show a fallback/no-injection line.

### BUG-141 — dedupe/empty paths

- Provider/engine candidate mapping: `crates/opencode-scopemux/src/provider.rs`,
  `engine.rs`.
- Runtime reminder/metadata: `crates/opencode-session/src/retrieval.rs`,
  `prompt.rs`.
- Count semantics/perf fields: coordinate with `SCOPE-029`; do not add a schema
  version bump unless required.
- Keep ranking order; collapse later duplicates to the first/best occurrence.

### SCOPE-028 — relevance and activation

- Provider/engine scoring and terms: `crates/opencode-scopemux/src/lib.rs`,
  `provider.rs`.
- Capability-profile/activation: `crates/opencode-types/src/workspace_intelligence.rs`,
  config docs, any `workspaceIntelligence.profiles` handling.
- Runtime gate/fallback: `crates/opencode-session/src/retrieval.rs`,
  `prompt.rs`.
- Coordinate with `SCOPE-022`; do not fork a second tokenizer/index. This card
  is the quality gate, not a parallel implementation of the keyword index.

### BUG-142 — telemetry integrity

- Turn emission: `crates/opencode-session/src/perf.rs`, `prompt.rs`.
- Sample shape/validation: `crates/opencode-util/src/perf.rs`.
- GPU/runtime sampler: `crates/opencode-server/src/runtime_perf.rs` (if it is a
  second writer).
- Endpoint resolution: wherever `endpoint_kind`/`target_endpoint_host` are
  computed from provider/base URL.
- Read/query defensive dedupe: `debug perf` and archive ingest (external).
- Preserve the existing bounded/non-blocking/no-text contract.

### SCOPE-029 — measurement joins

- Additive fields: `crates/opencode-util/src/perf.rs`,
  `crates/opencode-session/src/perf.rs`, `prompt.rs`, tool-call accounting.
- Local query: `crates/opencode-cli` `debug perf`.
- Archive: open/link the standards follow-up (`STD-246`); do not implement
  archive schema in this repo.
- Keep candidate paths on transcript metadata only; perf samples stay text-free
  and do not contain candidate paths.
- `task_outcome=unknown` is the default; never infer success from
  `finish_reason` or the absence of an error.

## Conflict and sequencing notes

- `BUG-140` and `BUG-141` both touch the reminder/metadata path: land BUG-140
  first, then rebase BUG-141.
- `BUG-141` and `SCOPE-028` both touch the provider/retrieval path: land
  BUG-141 before SCOPE-028.
- `BUG-142` and `SCOPE-029` both touch the perf sample: land BUG-142 before
  adding fields in SCOPE-029, or keep one PR per card and rebase.
- Do not combine these cards into one mega-PR; the evaluation needs each
  change attributable.
- `SCOPE-027` is updated as evidence, not as an implementation branch.

## Execution rules

- Follow the normal board workflow, with the worktree/PR/merge model above:
  branch from a synced `development`, implement in an isolated worktree, and
  open one PR per card targeting `development`.
- Merge each PR to `development` as soon as it is locally verified; QA runs on
  the merged `development` build, never on a fix branch.
- After each merge, move that card to `qa` and leave it there for the owner to
  test later. Do not promote to `done` in this handoff even if local
  verification passes.
- Remove the worktree and delete the merged branch before starting the next
  card; do not carry a worktree across cards.
- Never merge to `main` in this handoff.
- Record QA evidence on each card; do not promote to `done` without it.
- Keep the pre-fix SCOPE-027 findings intact; append post-fix evidence rather
  than rewriting the baseline.
- Do not auto-move `SCOPE-020` or `FUTURE-PROOFING-017`; they remain
  owner-gated.
- `EVAL-011` stays in `hold` until explicitly released; this handoff does not
  start it.

## Verification matrix

| Item | Required verification |
|---|---|
| BUG-140 | TUI span/snapshot tests for single-file, multi-file, duplicate-only, empty, fallback; live Qwen turn on `software-analysis` shows the compact summary and raw only via debug |
| BUG-141 | Unit/regression tests for duplicates, empties, mixed lists; live turn confirms one entry per distinct path in reminder and metadata |
| SCOPE-028 | Stopword/short/numeric fixtures; stale TGT-0005 on TGT-0007/0008 suppressed or de-prioritized; real code/symbol hit still injected; prose workspace does not auto-inject |
| BUG-142 | One sample per completed/aborted turn; OIZG endpoint is not `local`; loopback is `local`; `debug perf` and archive read dedupe historical rows |
| SCOPE-029 | Serialization/no-text tests; deduped counts; read/used accounting; truthful `task_outcome=unknown`; `debug perf` exposure |
| SCOPE-027 | Post-fix evidence appended with the same data sources and dedupe method; pre-fix baseline preserved |
| EVAL-011 | Not run here; release only after hold conditions and several weeks of usage |

## Cross-repo and existing gates

- `STD-246` (standards) — ingest/expose retrieval fields on the archive query.
  This handoff does not implement it; SCOPE-029 links it.
- `SCOPE-020` — owner live-usage/QA gate. This handoff supplies the evidence,
  not the sign-off.
- `SCOPE-021` — init-time scan/refresh cadence; the 4-6 s matrillobase1
  retrieval latency is relevant but remains that card's scope.
- `SCOPE-022` — candidate keyword pull; SCOPE-028 records the observed quality
  failure and adds the gate. Do not duplicate its index work.
- `SCOPE-023` / `SCOPE-024` / `SCOPE-025` / `SCOPE-026` — retrieval telemetry,
  negative cases, metadata, and local query surface.
- `FUTURE-PROOFING-017` — formal keep/expand/retire; only EVAL-011 completes it.
- `EVAL-011` — delayed same-study re-evaluation; hold.
- Existing `BUG-134` / `BUG-135` — the compaction disclosure and compaction
  filtering cards. They are related but not part of this handoff; reuse the
  disclosure affordance if useful, and do not reintroduce ScopeMux reminders
  into compaction.

## Completion criteria

This handoff is complete when:

- BUG-140 is merged and verified, and the chat shows a compact, intuitive pull
  summary with a raw debug escape hatch.
- BUG-141, SCOPE-028, BUG-142, and SCOPE-029 are merged with their QA evidence.
- SCOPE-027 has post-fix evidence appended without losing the pre-fix baseline.
- EVAL-011 remains in `hold` with the gates and same-study requirements
  recorded, and is not started unless the owner releases it.
- No ScopeMux card is promoted to `done` merely because it is implemented; QA
  and owner gates remain explicit.

## Out of scope

- Expanding ScopeMux to more models/workspaces.
- Choosing keep/expand/retire now.
- Reworking the model-facing prompt format beyond what the individual cards
  authorize.
- Archive implementation in this repository.
- A dashboard, leaderboard, or new telemetry system.
