---
id: "SCOPE-008"
title: "Feed retrieval provenance and map outcomes into the data flywheel"
priority: "P2"
type: "feature"
area: "SCOPE"
spec: "wiki/workspace-intelligence.md"
status: "qa"
created: "2026-10-24"
updated: "2026-12-22"
---

# Feed retrieval provenance and map outcomes into the data flywheel

## Summary

Record retrieval provenance and map outcomes as part of the owned data contract: provider,
WIP version, capability, map schema, candidates, confidence, plan signals, fallback reason,
and downstream task/review outcome.

This turns the map from a stateless helper into part of the compounding data asset.

## Why this exists

The map makes many choices: which nodes, which slice, which confidence, which delta. Today
those choices are not joined to outcomes, so the product cannot learn which retrieval was
useful. The decision log covers decisions; retrieval needs the same treatment.

## Scope

- Define a retrieval record joined to the decision log:
  - session/task/subagent id,
  - provider, WIP version, map schema,
  - capability and representation,
  - candidates, confidence, provenance,
  - plan signals and lifecycle,
  - fallback reason,
  - token/cost/latency,
  - downstream outcome (task success, review, human correction).
- Apply `wiki/decision-log-egress.md` sensitivity tiers and local-first rules.
- Do not log raw private code by default; use digests/spans/symbols.
- Provide a query for evaluation and a governed training export.
- Add retention/deletion for retrieval records and dependent exports.
- Link retrieval records to the task/review outcome.
- Add tests for join, egress denial, retention, and deletion.

## Acceptance criteria

- A retrieval can be joined to its downstream outcome.
- The record includes provider/version/map schema and fallback.
- Sensitive/secret content is not logged or sent to a hosted service.
- A governed export exists for evaluation/fine-tuning.
- Retention and deletion apply to retrieval records and exports.
- The data is usable to answer "did the map help this task?"

## Non-goals

- A data warehouse.
- Logging full source files.
- Training a model in this card.
- Sharing retrieval data across machines by default.

## Related

- `FUTURE-PROOFING-009` owned data-flywheel contract
- `FUTURE-PROOFING-013`
- `FUTURE-PROOFING-017`
- `DECISION-005` decision log
- `DECISION-016`
- `wiki/decision-log-egress.md`
- `wiki/workspace-intelligence.md`
- `invariants/workspace-intelligence.md`

## Implementation note — 2026-12-22 (SCOPE-008 refined onto existing perf telemetry)

SCOPE-023/024/025/026 already provide the per-turn retrieval emit, negative-case
labels, transcript metadata, and local read surface. SCOPE-008 therefore extends
that same text-free contract instead of adding a second store:

- Additive `PerfSample` fields: `retrieval_provider_version`,
  `retrieval_map_schema_version`, `retrieval_max_confidence`,
  `retrieval_plan_signal_count`, and the outcome join `task_id`, `task_stage`,
  `task_verification_status`, `task_review_status`, `task_reopened`
  (`PERF_SCHEMA_VERSION` stays 1).
- `record_type = "task"` outcome snapshots emitted on task-state transitions
  (`set_task`, `advance_task`, `complete`); turn samples carry the current task
  join. Join by `session_id` + `task_id`. Labels/ids only — no objective, notes,
  prompts, code, or candidate paths.
- `debug perf` filters by `--task-id` and the `tasks` summary joins per-task
  retrieval usage (turns, activations, providers, fallbacks, candidate/injected
  tokens) with the latest task outcome.
- Governed export `debug perf-export`: allowlisted minimized JSONL, drops
  host-identifying paths, manifest with schema/policy version/sensitivity/
  training flag/retention/delete-after; `secret` always denied, `sensitive`
  excluded from non-local training, owner-only file permissions
  (`wiki/decision-log-egress.md`).
- Retention/deletion `debug perf-prune`: atomic rewrite, requires a selector,
  preserves malformed lines, appends a text-free deletion tombstone
  (`retrieval-deletion/v1`), and prunes expired export manifests.

Prepared in worktree branch `feature/SCOPE-008-retrieval-outcome-flywheel`.
Verification so far: `cargo test -p opencode-util --lib perf` (12 passed),
`cargo test -p opencode-session --lib perf` (8 passed), `max_confidence` test
passed, `cargo check -p opencode-session -p opencode-cli` passed, `cargo fmt
--all --check` passed. Pending: PR merge to `development`, merged-development QA,
and the STD-246 archive ingest/query surface (extended to these fields).
