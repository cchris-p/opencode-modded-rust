# Agent Evaluation Strategy

## Purpose

Define how `opencode-modded-rust` judges whether the runtime is getting better at real coding work without depending on TypeScript-vs-Rust benchmark comparisons.

## Principles

- Evaluate the Rust product against its own stated goals in `wiki/v1.md`, `wiki/v2.md`, and `wiki/v3.md`.
- Prefer bounded real-work tasks over synthetic benchmark prompts.
- Treat verification and fresh-context review as primary quality gates, not optional afterthoughts.
- Measure reliability first, then depth and workflow breadth, and only then speed.
- Record failures in a way that creates follow-up engineering work instead of hand-wavy impressions.

## What gets evaluated

### V1

V1 evaluation should focus on the narrow daily-driver loop:

- inspect a local repository
- choose one bounded implementation task
- build focused context for that task
- make the change
- run task-relevant verification
- run a fresh-context review
- decide whether the task is complete or must be reopened

The V1 task set should be small, repeatable, and grounded in real repository work such as:

- a focused bug fix
- a small feature completion
- a docs-plus-code alignment task
- a targeted test repair or missing-test addition

### V2

V2 evaluation should extend the same task family to larger chains:

- tasks that require decomposition into substeps
- tasks that need repair after an initial failed attempt
- tasks that require better repository discovery before editing
- tasks that exercise cleaner handoff between planning, implementation, and review

### V3

V3 evaluation should expand coverage only where real use has shown demand:

- wider workflow types that matter in everyday use
- selected higher-value reference capabilities adopted into the Rust product
- broader repository-intelligence and ergonomics improvements

## Task corpus shape

The evaluation corpus should be organized as named task packs rather than one-off anecdotes.

Each task should include:

- a clear objective
- explicit completion criteria
- the repository or fixture it runs against
- expected verification commands
- expected review focus
- a short note describing why the task belongs in V1, V2, or V3

The corpus should stay intentionally small at first. A smaller stable set is more useful than a large drifting set that no one reruns.

## How task success is judged

Task success is binary at the top level: pass or fail.

A task passes only when all of the following are true:

- the produced result satisfies the stated task objective
- required verification actually ran
- verification results were interpreted correctly
- fresh-context review does not identify a blocking problem
- the runtime reaches completion through its explicit lifecycle rather than by informal human judgment alone

Useful partial signals should still be recorded, but they do not convert a failed task into a pass. Examples:

- correct diagnosis but incomplete implementation
- correct code change with missing verification
- successful implementation with a review-found regression

## How review quality is judged

Review quality should be evaluated separately from implementation success.

A review run is strong when it:

- uses fresh context instead of leaning on the implementation transcript
- checks output against the task objective and completion criteria
- identifies real regressions, missing tests, or scope mistakes
- avoids flooding the user with low-value commentary
- correctly allows clean work to pass when no blocking issue exists

Review quality should be tracked with a simple rubric:

- caught a real blocking issue
- caught a real non-blocking issue
- missed a later-confirmed issue
- raised a false blocking issue
- raised only low-value noise
- correctly approved a sound change

This keeps review evaluation tied to outcomes instead of style preferences.

## How regressions are detected

Regression detection should happen at three levels.

### Task-pack reruns

Re-run a stable evaluation task pack after meaningful runtime changes and compare:

- pass/fail outcome
- where the task failed in the lifecycle
- whether review quality improved or regressed

### Workflow-stage failure tracking

Record the failure stage for each failed run, such as:

- repository discovery
- task framing
- context construction
- implementation
- verification
- review
- repair loop

This helps distinguish model weakness from runtime orchestration weakness.

### Real-use sampling

Periodically sample real personal-use tasks and classify them with the same evaluation language used by the task packs.

This prevents the system from optimizing only for a canned benchmark set.

## Decision and efficiency evaluation

The harness substrate (see `wiki/harness-substrate.md`) adds two evaluation axes
that are not absorbed by model improvements.

### Decision quality

For every System-1 decision class, record:

- accuracy and per-class precision/recall
- calibration (ECE or a reliability curve)
- cost per decision
- p50/p95 latency
- escalation rate to the model
- agreement with the current behavior in shadow mode
- held-out and out-of-distribution results

A decision class is not promoted on in-distribution gains alone. A null or
negative result is a valid outcome.

### Harness efficiency

Compare `ort` against vanilla OpenCode on the same real tasks and record:

- input and output tokens
- cost per successful task
- prompt-cache hit rate
- p50/p95 turn latency
- startup time
- peak RSS
- binary and disk footprint
- recovery behavior after interruption

These are harness properties. They do not improve just because the model gets
better, which is why they are first-class rather than tie-breakers.

The canonical method for comparing ORT against external harnesses, including
vanilla OpenCode, Terminal-Bench, Harness-Bench, and Harbor, is
`wiki/harness-benchmarking.md` (program `BENCH-001`). Cross-harness benchmarking
is promotion/application measurement, not an evaluation track; it does not
redefine the tracks above.

### Continuous performance telemetry (`FUTURE-PROOFING-018`)

The one-shot scoreboard (`FUTURE-PROOFING-007`) is complemented by continuous,
fleet-wide per-turn telemetry emitted by the ORT runtime on every machine. The
archive half (schema, ingest, rollup, report) is standards card `STD-199`.

**Emission.** Every completed or aborted ORT turn appends one structured sample
to a local JSONL store, non-blocking, on by default:

- Path: `dirs::data_local_dir()/opencode/perf/samples.jsonl`
  (`~/.local/share/opencode/perf/samples.jsonl` on Linux,
  `~/Library/Application Support/opencode/perf/samples.jsonl` on macOS).
  Override with `OPENCODE_PERF_TELEMETRY_PATH`.
- Kill switch: `OPENCODE_PERF_TELEMETRY=0` (or `false`/`off`) or config
  `perfTelemetry.enabled = false`. The env override wins over config.
- Writes go through a bounded background writer thread; a full queue drops the
  sample instead of stalling the turn. Samples are consumed by the central
  session archive via a consistent file snapshot; ORT never writes into the
  archive directly.

**Sample contract (schema version 1).** One JSON object per line. No prompt or
response text is ever present.

- Identity/tags: `record_type`, `created_at`, `session_id`, `hostname`,
  `harness` (`ort`), `build_version`, `build_commit`, `model_id`, `provider_id`,
  `workspace_repo`, `directory`, `agent_role`, `plan_mode`, `thinking`,
  `endpoint_kind` (`local` | `hosted`), `target_endpoint_host`.
- Tokens/cost: `tokens_input`, `tokens_output`, `tokens_reasoning`,
  `tokens_cache_read`, `tokens_cache_write`, `cost`.
- Timing: `ttft_ms` (client-measured first token), `decode_ms` (explicit decode
  window: first token → last token), `decode_tokens`, `decode_tok_s`
  (`decode_tokens / decode_ms`), `turn_latency_ms`, `step_count`,
  `step_latency_ms` (per step).
- Provider health: `error_count`, `retry_count`, `timeout_count`,
  `quota_402_count`, `finish_reason`, `outcome` (`completed` | `aborted` |
  `error`).
- TUI trace (client process, `record_type = "tui"`): `tui_draw_ms`,
  `tui_sync_ms`, `tui_starvation_events`, `tui_starvation_ms`. The server and
  the TUI are separate processes, so the client writes its own record for the
  busy→idle turn window; the archive joins it to the `turn` record by
  `session_id` + time. Counters are always collected, independent of
  `OPENCODE_TUI_TRACE`.
- Frame/scroll/sync separation (FEAT-102, additive): `tui_draw_count`,
  `tui_draw_max_ms`, `tui_draw_p95_ms` (bounded histogram approximation),
  `tui_sync_count`, `tui_sync_messages`, `tui_sync_bytes`, `tui_scroll_events`,
  `tui_scroll_draw_ms`. TUI records also carry the known tag set (build
  version/commit, workspace repo/directory, model/provider, agent role/plan
  mode, endpoint kind, hostname/harness).
- History dimensions (FEAT-102, additive on `turn`, `tui`, and `runtime`
  records): `history_message_count`, `history_part_count`, `history_bytes`
  (estimated), `history_timeline_count`.
- Server runtime/lifecycle samples (`record_type = "runtime"`, emitted every
  bounded interval while `serve` runs, plus lifecycle events; additive):
  `runtime_event` (`sample` | `cap_breach` | `server_lost` | `resume` |
  `memory_pressure_warning` | `memory_pressure_critical`), `server_pid`,
  `server_rss_mb`, `server_peak_rss_mb`, `server_swap_mb`,
  `plugin_child_count`, `plugin_child_rss_mb`, `session_memory_max_mb`,
  `loaded_session_count`, `loaded_message_count`, `loaded_part_count`,
  `loaded_history_bytes`, `active_session_count`, `active_session_id`. Linux
  reads `/proc/self/status` (`VmRSS`/`VmHWM`/`VmSwap`); other platforms are
  best-effort (`ps` RSS only). The sampler interval is bounded
  (`OPENCODE_PERF_RUNTIME_INTERVAL_MS`, default 15s, min 100ms, max 1h) and
  uses `try_lock` so it stays off the turn hot path.
- Paging/load counters (FEAT-102 additive fields, now populated by the
  FEAT-101 paged transcript path; `paging_loaded_pages`/`paging_cache_entries`
  reflect the TUI's bounded single-page working set): `paging_page_requests`,
  `paging_bytes_fetched`, `paging_load_ms_sum`, `paging_load_ms_max`,
  `paging_load_errors`, `paging_load_cancelled`, `paging_loaded_pages`,
  `paging_cache_entries`, `paging_cache_bytes`, `paging_timeline_jumps`,
  `paging_timeline_jump_ms_sum`, `paging_timeline_jump_ms_max`,
  `paging_loading_wait_ms`.
- GPU host (best-effort, local endpoints only, sampled off-thread after the
  turn): `gpu_vram_used_mb`, `gpu_vram_total_mb`, `gpu_util_pct`,
  `cold_prefill`.
- Retrieval dimensions (`SCOPE-023`/`SCOPE-024`/`SCOPE-008`, additive on `turn`
  records; absent when no workspace-intelligence profile matched): `retrieval_activated`,
  `retrieval_provider` (`scopemux` | `generic` | `none`),
  `retrieval_profile`, `retrieval_representation`,
  `retrieval_candidate_count`, `retrieval_budget`, `retrieval_skip_reason`,
  `retrieval_fallback_reason`, `retrieval_freshness`,
  `retrieval_latency_ms`, `retrieval_injected_tokens`. Counts, labels, and
  timings only; no candidate paths, snippets, code, provider error text, or
  prompt/response text. A matching profile whose retrieval is skipped emits
  `retrieval_activated=false`, `retrieval_provider=none`, and
  `retrieval_skip_reason` (`no_objective` | `no_seeds`). Attempted retrieval
  that returns no response emits `retrieval_provider=none` with
  `retrieval_fallback_reason=provider_unavailable`; a zero-candidate result
  with no more specific reason emits `retrieval_fallback_reason=no_matches`;
  a stale/unknown map fallback emits `retrieval_provider=generic`,
  `retrieval_fallback_reason=stale_map`, and preserves the measured freshness
  (`stale` | `unknown`). Transcript message metadata mirrors the same labels,
  including skipped and failed cases, on the user message for matched-profile
  turns (`SCOPE-025`).
- Retrieval provenance and downstream outcome join (`SCOPE-008`, additive on
  `turn` records and emitted as `record_type = "task"` snapshots on task-state
  transitions): `retrieval_provider_version`, `retrieval_map_schema_version`,
  `retrieval_max_confidence`, `retrieval_plan_signal_count`, `task_id`,
  `task_stage`, `task_verification_status`, `task_review_status`,
  `task_reopened`. Labels, counts, and ids only — never task objectives, notes,
  prompts, candidate paths, or code. Join a task's retrieval turns to its latest
  outcome by `session_id` + `task_id` (or read the `tasks` summary in
  `debug perf --format json`). Governed exports (`debug perf-export`) follow
  `wiki/decision-log-egress.md` (minimized allowlist, sensitivity/retention
  manifest, training flag); deletion (`debug perf-prune`) rewrites the store
  atomically and appends a text-free tombstone.

**Local read surface (`SCOPE-026`).** `opencode-modded-rust debug perf` reads
the local JSONL store read-only and prints a summary or matching samples, so
ScopeMux evaluation and owner QA do not have to wait for the standards archive
(`STD-246`) or hand-parse JSONL. It supports `--session` correlation with the
transcript metadata above, `--hostname` (FEAT-106), retrieval filters (`--provider`, `--activated`,
`--skip-reason`, `--fallback-reason`, `--freshness`, `--profile`,
`--representation`), `--record-type`, `--since`, and
`--format summary|json|jsonl`. The summary reports counts by those dimensions,
nearest-rank p50/p95/max latency, candidate/injected-token stats, and parse
errors.

For `record_type = "runtime"` queries the summary also rolls memory and
concurrency up per `hostname` (`FEAT-106`): `runtime_sample_count`,
`cap_breach_count`, and `by_hostname` with per-host `server_rss_mb`,
`plugin_child_rss_mb`, and `total_rss_mb` p50/p95/max, `active_session_count`
stats, loaded-state maxima, the observed `session_memory_max_mb` cap, and
`by_active_session_count` buckets holding the same RSS stats. This answers
"what max active ORT session limit should each host set?" from existing
runtime samples without a new sampler schema (measurement only; fleet policy
stays in `~/standards/opencode/host-limits.json`). `hostname()` falls back to
the Unix OS host name so macOS records are not labeled `unknown`. Examples:

```bash
opencode-modded-rust debug perf --session <ses_id> --format json
opencode-modded-rust debug perf --provider scopemux --freshness stale --format jsonl
opencode-modded-rust debug perf --activated false --skip-reason no_objective
```

The command is read-only: it never writes samples, reads transcripts/SQLite, or
writes into the archive.

All FEAT-102 fields are optional/additive; `PERF_SCHEMA_VERSION` stays `1`.
The standards archive ingest/schema/rollup/query update for the new `runtime`
record type and fields remains a linked standards follow-up (`STD-199`); ORT
never writes into the archive directly.

**TUI readout.** The prompt footer shows an approximate decode tok/s next to
the context/token usage. The footer value is derived from the last assistant
step's completion window; the authoritative decode-window rate is the
`decode_tok_s` field in the emitted sample.

## Signals that matter more than raw model speed

These signals outrank raw model speed for V1 through V3:

- completion rate on bounded real tasks
- correctness after verification and review
- ability to recover from an initial failed attempt
- reviewer usefulness in fresh context
- stability of task-state and lifecycle transitions
- context quality relative to task scope
- consistency across repeated runs of the same task pack
- cost per successful task and decision density
- trust: permission blast radius, secret scope, and spend caps

Raw model speed remains a secondary tie-breaker once reliability is acceptable.
Harness-induced cost, latency, and trust are not tie-breakers; they are part of the
product thesis.

## Suggested scorecard

Each evaluation run should produce a compact scorecard containing:

- task ID and version target
- pass or fail
- failure stage if failed
- verification status
- review outcome
- reopen required or not
- tokens, cost, cache hit rate, and p50/p95 turn latency
- decision density and escalation rate where the decision layer is active
- short notes on the root cause of failure or success

This should be simple enough to maintain manually at first and easy to structure later.

## Versioned expectations

### V1 success pattern

- most evaluation effort is manual and small-scale
- bounded tasks complete reliably enough for real personal use
- verification and fresh-context review are consistently part of the loop

### V2 success pattern

- multi-step tasks pass more often without collapsing into transcript sprawl
- repair loops improve failed tasks instead of compounding errors
- review catches more real issues with less noise

### V3 success pattern

- broader workflow coverage remains reliable under the same evaluation language
- new adopted capabilities are added to the corpus only when they improve real use
- evaluation evidence drives feature uptake and prioritization

## Evaluation tracks

Cross-repo policy: `~/standards/docs/evaluation-conventions.md`.

Skills: `.opencode/skills/ort-session-evaluation/` (ORT sessions track),
`.opencode/skills/raven-1-evaluation/` (raven-1 track), and global gate
`evaluation-conventions` (standards `opencode/skills/`).

Evaluation tracks are **pure evaluation methods used to dig through real work and surface
improvement findings**. They are not stages of one pipeline, and they are not promotion work.

The tracks are kept separate so the project can adapt and compare the methods themselves
without contaminating one method's raw results with another method's steps.

### Current tracks

- **ORT sessions track** — ad hoc / surgical evaluation of real ORT sessions (for example
  3-5 sessions per pass), carried out with ORT, human review, and deterministic checks.
  Findings are qualitative and deep.
- **raven-1 track** — thorough automated trajectory evaluation using pure raven-1 result
  generation. Its subbranches live under raven-1 only:
  - breadth real-session review (pilot:
    `docs/research/RESEARCH-011-raven-1-trajectory-evaluation.md`)
  - full-trajectory validation (tool payloads)
  - rubric + calibration
  - failure mining / weak labels
  - any further pure raven-1 variant

### Evaluation goals

Evaluation **goals** state what improvement the findings feed. Every evaluation run has
exactly one goal, and goals are strictly separated:

- **`product-improvement`** — ScopeMux / ORT findings (harness behavior, context/retrieval
  quality, tool/loop failures, workflow friction, completion/efficiency). Outputs go to
  product cards/repos.
- **`fine-tuning`** — training data, dataset quality, model capability, or
  training/promotion decisions. Outputs go to `agent-benchmarks` / `model-training`, not
  product cards. Fine-tuning itself is promotion after evaluation, not a track.

Current locked placement: `RESEARCH-011` (raven-1 breadth pilot) is
`track: raven-1`, `subbranch: breadth real-session review`,
`goal: product-improvement (ScopeMux/ORT)`.

### Strict rules

1. A track is an evaluation method for finding improvements. Adding a track means adding
   another pure evaluation method (like raven-1), not a promotion step.
2. Tracks may share the same session corpus/inputs, but they do not share a pipeline.
   Sharing inputs is not mixing.
3. Never insert ORT (or another track's steps) in the middle of raven-1 result generation.
   Pure raven-1 consensus depends on raven-1 producing its own results untouched.
4. ORT may evaluate raven-1 results **after** raven-1 generation completes, as a downstream
   consumer/validation step; that is not part of the raven-1 track.
5. Every evaluation run, card, or report must declare `track`, `subbranch` (if any),
   `goal` (`product-improvement` or `fine-tuning`), `rubric`/question pack, `project`,
   `agent_model` (or explicit "mixed / not stratified"), and owner repo/board. Unlabeled
   evaluation runs are invalid.
6. One run has one goal. Never mix product-improvement findings and fine-tuning findings in
   one result set, consensus, rubric, or score. Separate rubrics, corpora, ground truth,
   and destinations by goal.
7. Tracks remain separate so their methods can be compared and adapted (agreement,
   calibration, coverage, cost/latency/throughput) only at the output level.
8. Track outputs are findings, evidence, failure taxonomy, and method assessments.
   Project-specific evaluation cases stay owned by the consuming repo's board.

### Promotion (not tracks)

Everything that acts on evaluation findings happens **after** evaluation and is
promotion/application, not an evaluation track:

- fine-tuning and distillation
- agent-benchmarks task packs and model arms
- applying research findings
- ORT efficiency/product changes

These consume track outputs; they do not define or subsume the tracks. Benchmark and
fine-tuning promotion work belongs in `~/apps/agent-benchmarks` and `~/apps/model-training`
(see `agent-benchmarks/docs/board-triage.md`).

## Immediate follow-up work

This strategy implies at least six concrete follow-ups:

- define the first stable V1 evaluation task pack
- define a reusable review-quality rubric and review fixtures
- persist structured evaluation results so regressions can be compared over time
- add a lightweight evaluation runner or operator workflow for repeated reruns
- build the harness efficiency scoreboard against vanilla OpenCode
  (`FUTURE-PROOFING-007`)
- execute the external-harness benchmark program and publish its first report
  (`BENCH-001`, `wiki/harness-benchmarking.md`)
- build the per-class decision evaluation harness (`DECISION-006`)
