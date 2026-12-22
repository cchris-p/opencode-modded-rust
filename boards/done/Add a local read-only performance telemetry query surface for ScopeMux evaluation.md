---
id: "SCOPE-026"
title: "Add a local read-only performance telemetry query surface for ScopeMux evaluation"
priority: "P1"
type: "feature"
area: "SCOPE"
spec: "wiki/agent-evaluation-strategy.md"
status: "done"
created: "2026-12-22"
updated: "2026-12-22"
---

# Add a local read-only performance telemetry query surface for ScopeMux evaluation

## Summary

Add a local, read-only query and summary surface over ORT's existing
performance-telemetry JSONL store so ScopeMux evaluation and the owner-QA gate
can inspect structured retrieval data on the machine that produced it, without
waiting for the standards-owned archive ingest or hand-parsing JSONL.

This is not a new telemetry system: it reads the existing `PerfSample` records
written by `FUTURE-PROOFING-018` / `FEAT-102` / `SCOPE-023` (plus the
negative-case fields from `SCOPE-024`) and emits summaries/filtered records. It
does not write samples, talk to the archive, or add a network surface.

## Why this exists

- ORT writes per-turn samples to `store_path()` (default
  `dirs::data_local_dir()/opencode/perf/samples.jsonl`, override
  `OPENCODE_PERF_TELEMETRY_PATH`; `crates/opencode-util/src/perf.rs:478-490`),
  but this repository has no consumer that reads them. Only the standards-owned
  archive ingest reads the file, and `STD-246` (ingest of `SCOPE-023` fields) is
  still `todo`, so the new retrieval dimensions are not yet queryable on the
  archive surface.
- The owner-QA/usage gate (`SCOPE-020`) and the measurement program
  (`FUTURE-PROOFING-017`) need concrete readouts: activation rate, skip and
  fallback reason counts, freshness distribution, provider/profile/
  representation counts, candidate counts, retrieval latency p50/p95, and
  injected tokens.
- Negative and silent cases (`SCOPE-024`) are only useful if they can be
  filtered and aggregated. Transcript metadata (`SCOPE-025`) gives per-message
  qualitative context; this surface gives the local quantitative view and can
  narrow to one session for cross-checking.
- Without a local read path, evaluation depends on raw JSONL parsing or the
  server log line `retrieval provider selected` (`prompt.rs:627`).

## Scope

### 1. Read-only telemetry reader/summary module

Implement a reusable read-only helper (in `crates/opencode-util`, alongside
`PerfSample` / `store_path()`; expose it publicly for the CLI and tests) that:

- resolves the input path as explicit `--path`, else
  `OPENCODE_PERF_TELEMETRY_PATH`, else `opencode_util::perf::store_path()`;
- reads the file line by line in read-only mode (never creates directories or
  writes; never touches SQLite, sessions, transcripts, or the archive);
- deserializes each line as `PerfSample`, skipping malformed/truncated/blank
  lines and counting them as `parse_error_count` without panicking;
- treats a missing file as an empty input (zero samples), not an error;
  unreadable or non-file paths return a clear non-zero error;
- filters parsed samples and computes the summary below.

### 2. CLI surface (`debug perf`)

Add a `Perf` variant to `DebugCommands` in `crates/opencode-cli/src/main.rs`
(alongside `debug paths` / `debug scopemux-queries`) with read-only flags:

- `--path <FILE>` — override the JSONL path.
- `--record-type <turn|tui|runtime>` — default `turn`.
- `--session <SESSION_ID>` — filter on `session_id`.
- `--provider <scopemux|generic|none>` — filter on `retrieval_provider`.
- `--activated <true|false>` — filter on `retrieval_activated`.
- `--fallback-reason <LABEL>` — filter on `retrieval_fallback_reason`.
- `--skip-reason <LABEL>` — filter on `retrieval_skip_reason`.
- `--freshness <LABEL>` — filter on `retrieval_freshness`.
- `--profile <NAME>` — filter on `retrieval_profile`.
- `--representation <LABEL>` — filter on `retrieval_representation`.
- `--since <RFC3339|unix-seconds>` — keep samples with `created_at` at or
  after the instant. `PerfSample.created_at` is epoch milliseconds
  (`crates/opencode-session/src/perf.rs:242`), so convert the `--since` input
  to milliseconds for the comparison; invalid input fails clearly.
- `--format <summary|json|jsonl>` — default `summary` (human-readable compact
  summary; `json` emits the summary object; `jsonl` emits the matching parsed
  `PerfSample` records one per line, with no summary wrapper).

Invalid filter/format/since values fail with a clear error and non-zero exit.

### 3. Summary output contract

The JSON summary object (stable keys; used by `--format json` and as the basis
for the human summary) includes:

- `path`, `record_type`, `sample_count`, `parse_error_count`,
  `retrieval_sample_count` (samples with any retrieval field present);
- count maps for present values: `by_provider`, `by_profile`,
  `by_representation`, `by_freshness`, `by_skip_reason`,
  `by_fallback_reason`; `by_activated` includes `true`, `false`, and `absent`
  counts;
- `retrieval_latency_ms`: `{count, p50, p95, max}` over present values;
- `retrieval_candidate_count`: `{count, sum, min, max}`;
- `retrieval_injected_tokens`: `{count, sum, max}`;
- `tokens_input_sum`, `tokens_output_sum`, `cost_sum`, and `turn_latency_ms`:
  `{count, p50, p95, max}` over present values.

Percentiles use nearest-rank on the sorted present values (`p50` = element at
`ceil(0.50 * n)`, `p95` = element at `ceil(0.95 * n)`, 1-based) so output is
deterministic; when there are no present values the object has `count: 0` and
`null` percentiles/max.

### 4. Tests and docs

- Unit tests for: path resolution/override behavior, filtering by each filter,
  summary counts and nearest-rank percentiles, malformed/truncated/blank lines,
  missing file, unreadable path error, `summary`/`json`/`jsonl` formats, and
  text-free output (only `PerfSample` fields; no transcript/db access).
- CLI test/smoke for flag parsing and exit behavior.
- Document the command in `docs/opencode-cli.md` and add ScopeMux evaluation
  usage examples to `wiki/agent-evaluation-strategy.md` ("Continuous
  performance telemetry"); mention that it complements the standards archive
  (`STD-246`) and does not write into it.

## Non-goals

- New telemetry fields or emitter changes (`SCOPE-024` owns `retrieval_skip_reason`
  and the negative-case labels; this card only filters/summarizes them).
- Transcript metadata changes (`SCOPE-025`) or reading transcripts/databases.
- Archive collector/index/schema/query changes (standards-owned `STD-246`).
- Dashboards, alerting, retention/rotation, file deletion, hosted upload, or any
  network surface.
- Changing the `PerfSample` schema/JSONL format or `PERF_SCHEMA_VERSION`.
- Operator authentication or remote/multi-host aggregation.

## Acceptance criteria

- [x] A read-only reader/summary helper exists in `opencode-util` and reads
      `PerfSample` JSONL from `--path`, `OPENCODE_PERF_TELEMETRY_PATH`, or
      `store_path()`, never creating or modifying files.
- [x] `opencode-modded-rust debug perf` supports the filters and
      `--format summary|json|jsonl` above; invalid values exit non-zero with a
      clear error.
- [x] The JSON summary includes every field in the output contract, with
      deterministic nearest-rank p50/p95 and empty-input handling.
- [x] Missing input file yields a zero-sample summary and exit 0; malformed,
      truncated, and blank lines are skipped and counted in
      `parse_error_count` without panic.
- [x] `--format jsonl` emits only matching parsed `PerfSample` lines; no
      prompt/response text, transcript data, or candidate paths are introduced
      by the command.
- [x] `--session` filtering enables correlating telemetry with the transcript
      metadata from `SCOPE-025`.
- [x] Unit tests cover filters, percentiles, malformed/missing/unreadable input,
      formats, and the no-write/no-text behavior; existing tests stay green.
- [x] `docs/opencode-cli.md` and `wiki/agent-evaluation-strategy.md` are
      updated.

## Verification

- `cargo test -p opencode-util --lib perf`
- `cargo test -p opencode-cli` (the CLI tests covering the new subcommand)
- `cargo fmt --all --check` and `cargo clippy` per `.github/workflows/ci.yml`.
- Smoke check against a fixture/synthetic `samples.jsonl`: run each format and a
  few filters, assert the summary counts and that the input file mtime/content
  are unchanged.
- With real local samples: run `debug perf --session <ses_id>` and compare the
  counts with the corresponding transcript message metadata labels.

## Dependencies

- Consumes the fields from `SCOPE-023` and the negative-case labels/fields from
  `SCOPE-024` (`retrieval_skip_reason`, `stale_map`, `no_matches`,
  `provider_unavailable`, freshness on fallback).
- Independent codepath (CLI + util reader); should land after `SCOPE-024` so
  the filters exist against real emitted data.

## Related

- `SCOPE-023` — retrieval dimensions on perf telemetry
- `SCOPE-024` — negative/silent retrieval outcomes on perf telemetry
- `SCOPE-025` — transcript message provenance for cross-check
- `SCOPE-020` — ScopeMux live-usage and owner-QA gate
- `FUTURE-PROOFING-017` — ScopeMux measurement and keep/expand/retire
- `FUTURE-PROOFING-018` — continuous performance telemetry
- `STD-246` — standards archive ingest/query follow-up (external)
- `docs/opencode-cli.md`, `wiki/agent-evaluation-strategy.md`

## Work note — 2026-12-22 (implementation merged)

- Implemented in PR #312 (`4f97819`) on
  `feature/SCOPE-026-local-perf-telemetry-query`, merged into `development`
  (`863e8ce`); all required CI checks passed.
- Verification: `cargo test -p opencode-util --lib perf` (9 passed),
  `cargo fmt --all --check`, `SCOPEMUX_SKIP_NATIVE_BUILD=1 cargo clippy -p
  opencode-util -p opencode-cli --all-targets`, `SCOPEMUX_SKIP_NATIVE_BUILD=1
  cargo build -p opencode-cli`; CLI smoke-tested summary/json/jsonl, filters,
  missing file, parse errors, and RFC3339 `--since` on a synthetic fixture.
- Post-merge QA on `development` remains in this lane.

## QA Report — 2026-12-22 (merged `development`)

- Artifact: `target/debug/opencode-modded-rust 0.1.27` built from merged
  `development` `9badf86`.
- Unit tests: `cargo test -p opencode-util --lib perf` (9 passed).
- CLI smoke on synthetic fixture `/tmp/perf-qa-fixture.jsonl` (4 turn samples,
  1 tui sample, blank + 2 malformed lines):
  - `--format summary|json|jsonl` produced the documented summary keys,
    `parse_error_count=3`, nearest-rank percentiles (`retrieval_latency_ms`
    p50=20.0/p95=30.0/max=30.0; `turn_latency_ms` p50=2000.0/p95=4000.0), and
    matching JSONL records.
  - Filters exercised: `--session`, `--provider`, `--activated`,
    `--fallback-reason`, `--skip-reason`, `--freshness`, `--profile`,
    `--representation`, `--record-type`, `--since`; all returned expected
    counts.
  - Missing file returned a zero-sample summary with exit 0; invalid
    `--since`/filter values exited non-zero with a clear error.
  - Fixture SHA256 and mtime were unchanged after all reads (read-only).
- Session correlation: `debug perf --path <live perf> --session
  ses_8a8189576efb46ecb8d8c4c917eaf89f --format json` reported
  `sample_count=1`, `retrieval_sample_count=1`, `by_provider={scopemux:1}`,
  `retrieval_candidate_count={count:1,sum:1,min:1,max:1}`,
  `retrieval_injected_tokens={count:1,sum:100,max:100}`,
  `by_freshness={fresh:1}`, `by_fallback_reason={none:1}`, matching the
  session's user-message `retrieval_*` metadata.
- No writes, no network, no transcript/SQLite reads; output contains only
  `PerfSample` fields and no prompt/response text or candidate paths.
- Result: **PASS**; card promoted `qa -> done`.
