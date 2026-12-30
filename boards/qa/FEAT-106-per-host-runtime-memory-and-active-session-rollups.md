---
id: "FEAT-106"
title: "Add per-host runtime memory and active-session rollups to the perf query surface"
priority: "P2"
type: "feature"
area: "FEAT"
spec: "wiki/agent-evaluation-strategy.md"
status: "qa"
created: "2026-12-24"
updated: "2026-12-24"
---

# Add per-host runtime memory and active-session rollups to the perf query surface

## Summary

Make ORT's existing runtime telemetry answer "what max active ORT session limit
should each machine set?" from data, without a new sampler schema.

The server runtime sampler (`crates/opencode-server/src/runtime_perf.rs`) already
writes `record_type = "runtime"` samples every 15s with process memory
(`server_rss_mb`, `server_peak_rss_mb`, `server_swap_mb`, `plugin_child_rss_mb`),
concurrency (`active_session_count`, `active_session_id`), loaded-session counts,
and the configured `session_memory_max_mb` cap. What is missing is a read-only
rollup: `opencode perf query` cannot filter by `hostname` and `PerfSummary`
(`crates/opencode-util/src/perf.rs`) aggregates only retrieval/token/turn
dimensions. Per-host and per-concurrency memory distributions must currently be
computed by hand from raw JSONL.

Extend the local query surface with additive runtime summary fields, a hostname
filter, and by-host / by-active-session-count buckets so the session-limit
question is answerable from one summary. Then use real fleet telemetry to record
a per-host max-active-session recommendation.

## Why this exists

Owner question: "what machine should set its max ort active session limits".
The fleet currently applies one uniform `max_agent_sessions` (soft 3 / ceiling 4)
to every host in `~/standards/opencode/host-limits.json`, with a per-session
memory cap (`session_memory_max_mb`) only on `matrillobase1`. Memory telemetry is
process-level and tagged with the active session at sample time, so per-session
RSS attribution is not available inside a shared server process; the honest
signal is process memory as a function of `active_session_count`, per host.

That signal exists in the raw store but not in the query/summary surface:

- `PerfQuery` (`crates/opencode-util/src/perf.rs`) has no `hostname` filter.
- `PerfSummary` has no `server_rss_mb`, `plugin_child_rss_mb`, total-tree RSS,
  `active_session_count`, loaded-state, or `cap_breach` aggregates and no
  per-host breakdown.
- `opencode perf query` (`DebugCommands::Perf`,
  `crates/opencode-cli/src/main.rs`) cannot scope a query to one machine.
- `opencode_util::perf::hostname()` returns `"unknown"` on macOS when
  `HOSTNAME` is unset and `/etc/hostname` is absent, so per-host rollups from
  macOS samples would collapse into `unknown`.

## Refined Contract (2026-12-24)

Scope confirmed with owner: query/summary rollups only (no new sampler schema),
plus a per-host max-active-session recommendation produced from real telemetry.

### 1. Hostname filter

- Add `hostname: Option<String>` to `PerfQuery`.
- `sample_matches_query` matches `sample.hostname == Some(query.hostname)` when
  the filter is set (same exact-match semantics as `session_id`).
- Add `--hostname <HOSTNAME>` to the `perf query` CLI (and the same filter to
  the local export path that builds `PerfQuery`, keeping the struct literal
  consistent).

### 2. Runtime summary and rollups (`opencode-util`)

All additions are additive to `PerfSummary` JSON and stay zero/empty for
non-runtime queries. No change to `PerfSample`, `PERF_SCHEMA_VERSION`, or the
sampler.

Add to `PerfSummary`:

- `runtime_sample_count: u64` — matched samples with `record_type == "runtime"`.
- `cap_breach_count: u64` — matched runtime samples with
  `runtime_event == "cap_breach"`.
- `by_hostname: BTreeMap<String, RuntimeHostSummary>` — one entry per observed
  `hostname` value (samples with no hostname use `"unknown"`).

`RuntimeHostSummary` (derive `Debug, Clone, Default, Serialize, PartialEq`):

- `sample_count: u64`
- `cap_breach_count: u64`
- `server_rss_mb: PercentileStats` — p50/p95/max of `server_rss_mb`
- `server_peak_rss_mb_max: Option<u64>` — max of `server_peak_rss_mb`
- `server_swap_mb_max: Option<u64>` — max of `server_swap_mb`
- `plugin_child_rss_mb: PercentileStats` — p50/p95/max of `plugin_child_rss_mb`
- `total_rss_mb: PercentileStats` — p50/p95/max of
  `server_rss_mb + plugin_child_rss_mb`
- `active_session_count: IntStats` — count/sum/min/max of `active_session_count`
- `loaded_session_count_max: Option<u64>`
- `loaded_history_bytes_max: Option<u64>`
- `session_memory_max_mb_max: Option<u64>` — highest configured per-session cap
  observed on that host (`None` when no cap is set)
- `by_active_session_count: BTreeMap<String, RuntimeConcurrencySummary>` keyed
  by the decimal `active_session_count` (`"0"`, `"1"`, ...)

`RuntimeConcurrencySummary`:

- `sample_count: u64`
- `server_rss_mb: PercentileStats`
- `plugin_child_rss_mb: PercentileStats`
- `total_rss_mb: PercentileStats`

Per-host aggregates consider only runtime samples; non-runtime samples still
contribute to the existing retrieval/token/turn summary as before. A runtime
sample missing a memory field contributes to counts but not that field's stats.

### 3. CLI summary rendering

`print_perf_summary` prints, when `runtime_sample_count > 0`:

- `runtime_samples` and `cap_breaches`
- one `host <hostname>: samples=.. cap_breaches=.. active_max=.. rss_p50=.. rss_p95=.. rss_max=.. total_rss_p95=.. cap_mb=..` line per host
- one `host <hostname> active=<n>: samples=.. rss_p50=.. rss_p95=.. rss_max=.. total_rss_max=..` line per concurrency bucket

Existing summary lines remain unchanged. `--format json` carries the new
structured fields.

### 4. Hostname fallback

- `opencode_util::perf::hostname()` keeps `HOSTNAME` env then `/etc/hostname`
  precedence, then on `unix` calls `gethostname` (via `libc`) before falling
  back to `"unknown"`. Fixes macOS samples reporting `unknown`; no sampler
  schema change.
- Add `libc` to `crates/opencode-util/Cargo.toml` (already used by other
  workspace crates).

### 5. Per-host session-limit recommendation

- Pull read-only runtime samples from real fleet telemetry (local store and/or
  the central session archive on CaveHouse) and inspect RSS vs
  `active_session_count` per host.
- Record a concise per-host recommendation (suggested `max_agent_sessions`
  soft/ceiling or "keep uniform 3/4" with evidence) in this card's Dev Notes and
  a short `docs/per-host-session-limits.md` note with the method, date, data
  source, and limits/caveats.
- Do **not** edit `~/standards/opencode/host-limits.json` in this card; the
  fleet policy change stays a separate standards follow-up.

## Acceptance

- [ ] `opencode perf query --record-type runtime --hostname <host>` filters
      samples and summary to that host.
- [ ] `PerfSummary` JSON exposes `runtime_sample_count`, `cap_breach_count`,
      `by_hostname`, and per-concurrency buckets with the fields above; values
      are correct for a synthetic sample set tested in `opencode-util` unit
      tests.
- [ ] `print_perf_summary` renders the runtime/host lines and leaves non-runtime
      summaries unchanged.
- [ ] `hostname()` returns the real host name on macOS instead of `unknown`
      when env/`/etc/hostname` are absent (unit-testable helper path) and does
      not regress Linux behavior.
- [ ] `cargo test -p opencode-util perf` and `cargo test -p opencode-cli`
      (relevant tests) pass; workspace formatting/clippy clean for touched
      crates.
- [ ] Per-host recommendation recorded with data provenance in Dev Notes and
      `docs/per-host-session-limits.md`.

## Scope

- `crates/opencode-util/src/perf.rs` (`PerfQuery`, `PerfSummary`, runtime
  rollups, `hostname()`, unit tests)
- `crates/opencode-util/Cargo.toml` (`libc`)
- `crates/opencode-cli/src/main.rs` (`--hostname`, `print_perf_summary`)
- `docs/opencode-cli.md`, `wiki/agent-evaluation-strategy.md`,
  `docs/per-host-session-limits.md`
- Read-only fleet telemetry analysis for the recommendation

## Non-Goals

- No per-session RSS attribution inside a shared server process (not measurable
  reliably without isolating sessions; the concurrency-vs-RSS distribution is
  the accepted proxy).
- No change to the runtime sampler cadence or `PerfSample` schema.
- No change to `~/standards/opencode/host-limits.json` or the launcher.
- No archive-side (standards) schema change; the archive already has its own
  `perf query`/`perf rollup`.
- No new telemetry system.

## Constraints

- Keep records text-free and the existing bounded, non-blocking sink contract.
- `PerfSummary` additions must be additive and not break existing consumers.
- Read-only on the central session archive; never run collect/sync/wipe.
- Preserve existing summary output lines and filters.

## Verification

- Unit tests in `crates/opencode-util/src/perf.rs`: hostname filter, per-host
  rollups (including two hosts, multiple concurrency buckets, missing optional
  fields, cap-breach counting), and unchanged non-runtime summary shape.
- CLI test/compile for the new `--hostname` argument and summary rendering.
- Run the local `opencode perf query --record-type runtime --format summary` and
  a filtered `--hostname` query on the built binary.
- Validate the recommendation against real archive/local runtime samples and
  record the query used.

## Related Items

- `FEAT-102` — Extend performance telemetry with long-session history, memory,
  and paging dimensions (qa; owns the runtime sampler and memory fields this
  card rolls up).
- `SCOPE-023` — Add retrieval dimensions to performance telemetry and archive
  query surface (qa; prior additive `PerfQuery`/`PerfSummary` extension pattern).
- `BUG-103` — unbounded session memory / host OOM (done; lineage for the
  per-session memory cap and `session_memory_max_mb`).
- `FEAT-101` — paginated/bounded session transcript (done; loaded-history
  fields in runtime samples).
- `FEAT-090` — two-level memory pressure warnings (done; TUI system-memory
  signal, distinct from process RSS sampling).
- Cross-repo: `~/standards/opencode/host-limits.json` and
  `~/standards/docs/agent-session-cap.md` (`OPS-007`); policy edit stays
  standards-owned.

## Dev Notes

Implemented 2026-12-24.

### Implementation

- `crates/opencode-util/src/perf.rs`:
  - `PerfQuery.hostname: Option<String>` exact-match filter in
    `sample_matches_query`.
  - Additive `RuntimeConcurrencySummary` / `RuntimeHostSummary` and
    `PerfSummary.{runtime_sample_count, cap_breach_count, by_hostname}`.
  - `query_perf_samples` rolls `record_type = "runtime"` samples up per host and
    per `active_session_count` bucket; total RSS is `server_rss_mb +
    plugin_child_rss_mb`; missing optional fields are skipped from stats; a
    missing hostname rolls up under `unknown`.
  - `hostname()` now falls back to Unix `libc::gethostname` after `HOSTNAME` env
    and `/etc/hostname` (fixes macOS records reporting `unknown`). Added `libc`
    to `opencode-util` for `cfg(unix)` only.
- `crates/opencode-cli/src/main.rs`: `--hostname` on `debug perf` and
  `debug perf-export`; `print_perf_summary` prints `runtime_samples`,
  `cap_breaches`, one `host <hostname>:` line, and one
  `host <hostname> active=<n>:` line per bucket when runtime samples are
  present.
- Docs: `docs/opencode-cli.md`, `wiki/agent-evaluation-strategy.md`,
  `docs/per-host-session-limits.md`.
- No `PerfSample` schema, `PERF_SCHEMA_VERSION`, or sampler cadence change.

### Verification

- `cargo test -p opencode-util --lib perf` — 14 passed (including new
  `runtime_rollups_group_by_host_and_active_session_count` and
  `hostname_buffer_parsing_trims_nul`).
- `cargo check -p opencode-cli`, `cargo build -p opencode-cli --bin opencode-modded-rust`.
- Local store query: `debug perf --record-type runtime --format summary` and
  `debug perf --record-type runtime --hostname unknown --format json` produced
  per-host/concurrency rollups (117,485 runtime samples, active_max=2, server
  RSS p50/p95/max 78/326/774 MB, total RSS p95 523 MB; pre-fix records were
  labeled `unknown`).
- Read-only fleet analysis over CaveHouse archive runtime samples (7 hosts,
  184,929 samples, 2026-12-17..2026-12-23) recorded in
  `docs/per-host-session-limits.md`.

### Recommendation (2026-12-24)

- **Keep uniform soft 3 / ceiling 4** on every host; no host needs a lower
  active-session limit on this evidence.
- **Keep `matrillobase1` `session_memory_max_mb=8192`**: it is the only bounded
  host, with a 7,500 MB peak total-tree RSS (~92% of cap, 0 cap breaches) that
  occurred at `active_session_count=0`, so memory peaks are not
  concurrency-driven.
- **Do not raise any host**: across 184,929 runtime samples only 22 showed 2
  active sessions and none showed 3+ (15s sampling may miss short overlaps).
- Optional separate standards policy decision: consider a generous per-session
  memory bound on hosts without one as a guardrail against process-level
  outliers unrelated to concurrency.
- `~/standards/opencode/host-limits.json` was not modified (standards-owned).

### QA handoff

- PR merged into `development` on 2026-12-24; QA the merged `development` build.
- Verify: `opencode-modded-rust debug perf --record-type runtime --format summary`
  (and `--hostname <host>` / `--format json`) against a store with runtime
  samples; expect `runtime_samples`, `cap_breaches`, per-host and
  per-active-count lines, and `by_hostname` in JSON.
- Recommendation evidence: `docs/per-host-session-limits.md`.

## Next Agent Instructions

**Current state:** Implementation merged into `development` at `870305b` (PR
#318); card is in `qa`; no worktree remains.
**Start here:** this card and `docs/per-host-session-limits.md`.
**Verify:** build the merged `development` binary (`ort-build`), then run
`opencode-modded-rust debug perf --record-type runtime --format summary`
and the same query with `--format json` / `--hostname <host>` against a store
with runtime samples. Expect `runtime_samples`, `cap_breaches`, per-host and
per-active-count lines, and `by_hostname` in JSON.
**Known issues:** memory is process-level (no per-session RSS attribution);
15s sampling can miss short session overlaps; two archived hosts had pre-fix
`hostname=unknown`.
**Gates:** QA verification on the merged `development` build; any change to
`~/standards/opencode/host-limits.json` is a separate owner/standards decision
(not made here).
**Do not:** edit `~/standards/opencode/host-limits.json` without an owner
decision; promote this card to `done` without recorded QA.
**References:** PR #318, `docs/per-host-session-limits.md`,
`docs/opencode-cli.md`, `wiki/agent-evaluation-strategy.md`.
