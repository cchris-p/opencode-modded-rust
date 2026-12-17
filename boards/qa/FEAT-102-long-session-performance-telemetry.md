---
id: "FEAT-102"
title: "Extend performance telemetry with long-session history, memory, and paging dimensions"
priority: "P2"
type: "feature"
area: "FEAT"
spec: "wiki/agent-evaluation-strategy.md"
status: "qa"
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

- [x] A long-running/stuck turn emits periodic runtime samples with server RSS,
      peak RSS/swap where available, plugin-child aggregate memory, loaded
      session/message/history counts, and configured cap value.
- [x] Cap breach, server-lost, and resume events can be correlated in telemetry
      with the active session and configured bound (no prompt text).
- [x] Turn/tui/runtime samples expose history-size dimensions (messages, parts,
      bytes, prompt/timeline count) and paging/load dimensions (page count/bytes/
      latency/errors/cache, timeline jump, loading wait).
- [x] TUI records expose per-frame draw max/p95 (or bounded equivalent) and
      scroll/sync work separately from total turn duration.
- [x] TUI records carry build/workspace/model/provider tags where known.
- [x] Existing `FUTURE-PROOFING-018` turn/tui consumers remain compatible; local
      JSONL and central archive ingest/query work with the new fields (archive
      change tracked/linked as standards `STD-238`; CaveHouse deploy/read QA
      remains on that card).
- [x] Sampling remains non-blocking/bounded with kill switch respected and no
      measurable turn-latency regression.
- [x] Tests cover sample serialization, runtime parsing/fallback, tag
      propagation, paging counter aggregation, and archive-compatible JSON;
      the existing bounded writer path is unchanged.
- [x] A real long-session sample demonstrates history/RSS/page correlation and
      is recorded on `FEAT-101`/`BUG-103` as the baseline/after comparison.
      (Completed-turn live TUI sample captured 2026-12-16: `tui` record has
      `history_message_count=403`, `paging_page_requests=1`,
      `paging_bytes_fetched=47,303`, `paging_load_ms_max=9.13`, `paging_loaded_pages=1`,
      `paging_cache_bytes=47,303`, `tui_draw_max_ms=7.72`, `tui_sync_messages=80`,
      `tui_sync_bytes=47,030`; a second turn with timeline jump has
      `paging_timeline_jumps=1`, `paging_timeline_jump_ms_max=13.87`.)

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

## Implementation — 2026-12-16 (FEAT-102)

- **Frozen additive schema (`PERF_SCHEMA_VERSION = 1`)** in
  `crates/opencode-util/src/perf.rs`: history fields
  (`history_message_count`, `history_part_count`, `history_bytes`,
  `history_timeline_count`), loaded/active state (`loaded_*`, `active_*`),
  process memory/cap (`server_pid`, `server_rss_mb`, `server_peak_rss_mb`,
  `server_swap_mb`, `plugin_child_count`, `plugin_child_rss_mb`,
  `session_memory_max_mb`), paging counters (`paging_*`, frozen zero until
  FEAT-101 wires the paged path), TUI frame/sync/scroll dimensions
  (`tui_draw_count`, `tui_draw_max_ms`, `tui_draw_p95_ms`, `tui_sync_count`,
  `tui_sync_messages`, `tui_sync_bytes`, `tui_scroll_events`,
  `tui_scroll_draw_ms`), and `runtime_event`.
- **Server runtime sampler** (`crates/opencode-server/src/runtime_perf.rs`):
  periodic `record_type = "runtime"` sample (default 15s; bounded override
  `OPENCODE_PERF_RUNTIME_INTERVAL_MS`, clamped 100ms..1h), Linux
  `/proc/self/status` RSS/peak/swap with macOS `ps` RSS fallback, plugin-host
  child pids via `PluginLoader::child_pids()` (try_read), loaded session/message/
  part/history estimates via `try_lock`, active prompt session id/count from
  `ACTIVE_PROMPTS` try_read, configured cap from
  `OPENCODE_SESSION_MEMORY_MAX_MB`. Emits one-shot `runtime_event = "cap_breach"`
  when server-tree RSS reaches the configured bound. Config `perfTelemetry.enabled`
  is applied at server startup.
- **TUI records** (`crates/opencode-tui/src/trace.rs`, `app.rs`): bounded
  32-bucket draw histogram for p95 + max/count, sync count/messages/bytes,
  scroll events/scroll-draw ms, paging counter API (`record_page_request`,
  `record_page_loaded`, `record_load_error`, `record_load_cancelled`,
  `set_loaded_pages`, `set_cache_entries`, `record_timeline_jump`,
  `record_loading_wait`), full tag propagation (build version/commit,
  workspace repo/directory, model/provider, agent role/plan mode, endpoint
  kind, host), history stats from the active session, and bounded lifecycle
  events (`server_lost`, `resume`, `memory_pressure_warning`,
  `memory_pressure_critical`). `sync_session_from_server` records response byte
  size via `ApiClient::get_messages_with_size`.
- **Turn records** (`crates/opencode-session/src/perf.rs`, `prompt.rs`): history
  dimensions estimated from the session at turn start and completion; existing
  token/timing/health fields preserved.
- **Docs**: telemetry contract updated in `wiki/agent-evaluation-strategy.md`.
  Standards archive ingest/schema/rollup/query for `record_type = "runtime"` and
  the new additive fields remains the linked standards follow-up (`STD-199`).

## Verification (FEAT-102 implementation)

- `cargo fmt --all --check` — pass.
- `cargo clippy -p opencode-util -p opencode-session -p opencode-plugin -p opencode-tui -p opencode-server --all-targets` — pass (warnings only; repo-wide pre-existing clippy warnings remain).
- `cargo test -p opencode-util perf:: -- --test-threads=1` — 5 passed.
- `cargo test -p opencode-session perf:: --lib -- --test-threads=1` — 3 passed.
- `cargo test -p opencode-tui trace:: --lib -- --test-threads=1` — 5 passed.
- `cargo test -p opencode-server runtime_perf:: --lib -- --test-threads=1` — 3 passed.
- Live binary build/long-session capture on this host was not completed in this
  pass: the local CLI link needs the pinned native bundle (the cached prebuilt
  bundle is stale for the current scopemux link symbols and
  `third_party/scopemux-core` is absent). The next baseline pass should run on a
  clean `ort-build`/CI-produced binary and record the real runtime/turn/tui
  samples on FEAT-101/BUG-103.

## Next step (sequence)

- Capture the pre-FEAT-101 baseline on the current `development` build using
  these durable fields, then implement FEAT-101 paging/bounded memory and capture
  after evidence with the same schema.

### FEAT-101 baseline sample — 2026-12-16

- Captured real `runtime` records on a 2,000-message synthetic long-session
  fixture before/after FEAT-101 using `FEAT-102` fields (`server_rss_mb`,
  `loaded_message_count`, `loaded_history_bytes`, `plugin_child_*`); evidence is
  recorded on `FEAT-101`/`BUG-103`.
- Live interactive TUI telemetry sample remains pending because the full TUI
  terminal flow has not yet been exercised in this pass. Paging counters are now
  wired from the TUI paged path; a real TUI run should verify
  `paging_page_requests/bytes/load/timeline_jumps` and `tui_draw_max_ms` in
  `samples.jsonl` before closing the real-long-session acceptance item.

### Live TUI partial sample — 2026-12-16

- Live TUI attached to the 2,000-message synthetic session recorded `runtime`
  samples (`loaded_message_count=0`, `loaded_history_bytes=0`, `server_rss_mb` ~109)
  and TUI trace `SYNC messages=80 bytes=366749` on initial page + page loads on
  scroll/timeline jump. No completed turn was run, so a `tui` sample with
  populated `paging_*` counters still needs to be captured for final closure.


### Completed-turn TUI sample — 2026-12-16

- Local mock OpenAI-compatible provider + isolated 400-message synthetic
  long-session fixture; live TUI attached with `OPENCODE_PERF_TELEMETRY_PATH`.
- Captured `turn` records (`outcome=completed`, history_message_count 402/404)
  and `tui` records:
  - scroll-during-busy turn: `tui_draw_count=131`, `tui_draw_max_ms=7.72`,
    `tui_sync_count=5`, `tui_sync_messages=80`, `tui_sync_bytes=47,030`,
    `tui_scroll_events=25`, `paging_page_requests=1`,
    `paging_bytes_fetched=47,303`, `paging_load_ms_max=9.13`,
    `paging_loaded_pages=1`, `paging_cache_entries=1`,
    `paging_cache_bytes=47,303`, `paging_loading_wait_ms=13.23`.
  - timeline-jump-during-busy turn: `paging_page_requests=1`,
    `paging_bytes_fetched=47,214`, `paging_load_ms_max=9.08`,
    `paging_timeline_jumps=1`, `paging_timeline_jump_ms_max=13.87`,
    `paging_loading_wait_ms=13.87`.
- Standards archive compatibility is implemented and unit-tested as `STD-238`
  (collector allowlist, additive `perf_samples` migration/columns, `runtime`
  record type and query support); CaveHouse deploy/fleet read check remains on
  `STD-238`. Local round-trip of the real live sample through
  collector -> index -> query succeeded (28 records: 26 runtime, 1 tui, 1 turn;
  TUI paging/timeline fields preserved). Standards commit `4088e89`.
