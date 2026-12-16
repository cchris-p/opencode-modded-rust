---
id: "FEAT-102"
title: "Extend performance telemetry with long-session history, memory, and paging dimensions"
priority: "P2"
type: "feature"
area: "FEAT"
spec: "wiki/agent-evaluation-strategy.md"
status: "todo"
created: "2026-12-16"
updated: "2026-12-16"
---

# Extend performance telemetry with long-session history, memory, and paging dimensions

## Summary

Extend ORT's existing performance telemetry (`FUTURE-PROOFING-018` + standards
`STD-199`) so long-session performance and memory questions can be answered from
data instead of one-off manual sampling. Add server runtime/memory samples,
history-size fields, TUI frame/scroll/paging dimensions, and complete tag
propagation on TUI records. Keep the existing bounded, non-blocking, text-free
contract and compatible with the archive ingest/query surface.

This is the measurement companion to `FEAT-101` (paged/bounded transcript) and
`BUG-103` (per-session memory cap/host OOM). It does not replace them; it makes
their cause and before/after effects visible in the durable store.

## Why this exists

The current emitter is useful but not sufficient for long-session memory/paging
attribution:

- `PerfSample` (`crates/opencode-util/src/perf.rs`) has per-turn timing/token/trace
  fields, but **no** message/part count, history bytes, server RSS, page size/
  latency, or loaded-page/cache dimensions.
- `TurnPerf` (`crates/opencode-session/src/perf.rs`) emits only when a turn ends
  (drop guard). A very long or wedged turn that grows memory may emit nothing
  until it ends, and it never reports process memory over time.
- The TUI `tui` record (`crates/opencode-tui/src/trace.rs:300-337`) only carries
  `session_id`, hostname, harness and accumulated `tui_*` turn-window deltas. It
  does not carry build/model/provider/workspace tags, and does not separate
  per-frame draw or scroll/load cost from total turn duration.
- Existing `tui_*` values are accumulated busy→idle deltas, so a long provider
  turn can dominate them; fleet archive data (2026-12-16: 322 `tui` records,
  `tui_draw_ms` p95 217 s / max 1,320 s, `tui_sync_ms` max 16.96 s) shows the
  signal exists but cannot attribute it to history size, frame cost, or RSS.
- Local TUI trace shows sync latency scaling with message count (6-msg ≈ 1.1 ms,
  244-msg ≈ 21.8 ms median), but that message count is not in the perf sample.

## Scope

### 1. Server runtime and memory samples

- Emit a periodic, non-blocking runtime sample while a server is running, even
  during a long or stalled turn, and an event sample on memory-cap breach /
  server-lost / resume paths where practical.
- Capture process memory on Linux primary (`/proc/self/status` VmRSS/VmHWM/
  VmSwap or equivalent) with best-effort macOS support; distinguish server process
  from plugin-host children where measurable (count + aggregate RSS).
- Capture loaded-state dimensions: loaded session count, loaded message/part
  counts, estimated history bytes, active session id/counts, and the configured
  per-session memory bound (`OPENCODE_SESSION_MEMORY_MAX_MB` semantics) when set.
- Sampling must be bounded-interval, off the turn hot path, and safe when files
  or platform probes are unavailable.

### 2. History, paging, and scroll dimensions

- Add history-size fields to applicable records: session message count, part
  count, persisted/estimated history bytes, and user-prompt/timeline count.
- Add paging/load counters: page requests, bytes fetched, load latency (sum/max),
  errors/cancelled loads, loaded page count, cache bytes/entries, timeline-jump
  count/latency, and loading-indicator wait time where available.
- Add TUI frame/scroll diagnostics separated from turn totals: draw count, max
  draw time, p95 draw time (or bounded histogram percentile), sync count/messages/
  bytes, and scroll/redraw work during scroll/idle versus turn busy windows.
- Keep high-frequency aggregation in memory and emit only bounded samples; never
  write per-frame lines to disk unless existing trace opt-in is enabled.

### 3. Tag completeness

- Ensure TUI records carry the same useful dimensions as turn records where
  known: build version/commit, workspace repo/directory, model/provider, agent
  role/mode, endpoint kind, and hostname (best effort; avoid `unknown` when a
  local fallback exists).
- Keep existing turn/tui records backward-compatible; additive optional fields
  are preferred, with a schema-version bump only if semantics require it.

### 4. Archive compatibility and documentation

- Document the new fields/record types in `wiki/agent-evaluation-strategy.md`
  and the sample contract; update the standards archive ingest/schema/rollup/
  query surface as a linked standards follow-up (standards owns archive schema,
  `STD-199`).
- Preserve redaction/retention: no prompt or response text, no secrets; only
  numeric/ID dimensions.

## Non-goals

- A new dashboard, alerting system, or Zabbix integration.
- Replacing Flameox CPU profiling (`FEAT-069`).
- Changing model/provider routing or turn semantics.
- Adding text payloads to perf samples or uploading outside the local/fleet
  archive path.
- Rebuilding the existing turn/TUI metric definitions beyond additive fields
  needed for long-session attribution.

## Acceptance criteria

- [ ] A long-running/stuck turn emits periodic runtime samples with server RSS,
      peak RSS/swap where available, plugin-child aggregate memory, loaded
      session/message/history counts, and configured cap value.
- [ ] Cap breach, server-lost, and resume events can be correlated in telemetry
      with the active session and configured bound (no prompt text).
- [ ] Turn/tui/runtime samples expose history-size dimensions (messages, parts,
      bytes, prompt/timeline count) and paging/load dimensions (page count/bytes/
      latency/errors/cache, timeline jump, loading wait).
- [ ] TUI records expose per-frame draw max/p95 (or bounded equivalent) and
      scroll/sync work separately from total turn duration.
- [ ] TUI records carry build/workspace/model/provider tags where known.
- [ ] Existing `FUTURE-PROOFING-018` turn/tui consumers remain compatible; local
      JSONL and central archive ingest/query work with the new fields (archive
      change tracked/linked in standards).
- [ ] Sampling remains non-blocking/bounded with kill switch respected and no
      measurable turn-latency regression.
- [ ] Tests cover sample serialization, bounded writer behavior, runtime
      parsing/fallback, tag propagation, paging counter aggregation, and
      archive-compatible JSON.
- [ ] A real long-session sample demonstrates history/RSS/page correlation and
      is recorded on `FEAT-101`/`BUG-103` as the baseline/after comparison.

## Verification

- Unit tests in `opencode-util`, `opencode-session`, `opencode-tui`, and
  `opencode-server` for new fields/counters and no-text invariants.
- `cargo fmt --all --check`, `cargo clippy` on touched crates, targeted
  `cargo test ... -- --test-threads=1`.
- Live `ort` long-session run: verify local `perf/samples.jsonl` has runtime,
  turn, and tui records with history/memory/paging fields; verify kill switch
  `OPENCODE_PERF_TELEMETRY=0` suppresses them.
- Archive pass: confirm `standards-session-archive perf query --json` returns
  the new dimensions after collector/index update (read-only verification).

## Sequencing decision — 2026-12-16

- Implement this card before `FEAT-101` evidence capture is finalized, so the
  pre-change baseline and after-fix comparison use the same durable schema.
- Preserve the existing fleet/local findings already recorded on `FEAT-101` as
  preliminary evidence; do not discard them.
- If `FEAT-101` starts first, keep schema/field definitions here authoritative
  and land the runtime/history/frame fields before either card's final QA.

## Implementation Plan

1. Define additive schema/record changes and update the perf contract docs.
2. Add server runtime sampler + cap/lifecycle events; wire memory/history
   reading without blocking the server lock/turn path.
3. Add history/paging/scroll counters to TUI trace/perf aggregation and complete
   TUI tags.
4. Update standards archive ingest/index/query contract (linked standards
   follow-up; do not write into archive from ORT).
5. Verify with tests, kill switch, local sample, archive read, and a long-session
   measurement; feed results into `FEAT-101` baseline.

## Related Items

- `FUTURE-PROOFING-018` Continuous fleet-wide performance telemetry for the ORT
  harness (`done`) — current emitter/sink; this card extends its dimensions.
- standards `STD-199` Ingest ORT per-turn performance telemetry into the central
  session archive (`done`) — archive ingest/read surface to extend for new fields.
- `FEAT-101` Paginate long-session transcript loading with bounded server and TUI
  history memory (`todo`) — primary consumer of these dimensions; its baseline
  findings identified these gaps.
- `BUG-103` A single ORT session can reach ~30 GB RSS and trigger a host-wide OOM
  (`qa`) — needs runtime RSS/history/cap-event samples to attribute growth and
  verify the cap.
- `BUG-049` Fix long-session lag with a bounded render window (`done`) — render
  cost baseline; needs per-frame and history-size dimensions.
- `BUG-093` Session persistence rewrites every message (`done`) — storage/history
  bytes context; keep read/persistence metrics coordinated.
- `FEAT-069` Profile ORT CPU hotspots with Flameox perf capture (`todo`) —
  host-side CPU profile complement, not a replacement.
