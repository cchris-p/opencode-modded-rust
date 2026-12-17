---
id: "FEAT-101"
title: "Paginate long-session transcript loading with bounded server and TUI history memory"
priority: "P1"
type: "feature"
area: "FEAT"
spec: "invariants/runtime-lifecycle.md"
status: "done"
created: "2026-12-16"
updated: "2026-12-17"
---

# Paginate long-session transcript loading with bounded server and TUI history memory

## Summary

Make long-session history a paged, on-demand view instead of a whole-transcript
working set. A session may retain its full durable transcript in SQLite, but the
server and TUI must not load, clone, or retain the entire history in memory just
to open, scroll, or navigate a session. The TUI should show a bounded page/window
of the transcript, load older/newer pages as needed with a visible loading state,
and support jumping to any conversation point from the timeline without requiring
all message bodies to be resident.

This is the permanent working-set/perf counterpart to the per-session memory cap
in `BUG-103`: the cap contains a runaway process, while this card removes the
need for a long session to keep growing its history working set at all.

## Why this exists

Owner-reported symptoms on long sessions (2026-12-16):

- Opening and scrolling a long conversation gets slower as history grows, and
  scrolling all the way up is especially slow.
- Token output slows down over long sessions and the session can feel likely to
  crash.
- Slowness may affect other sessions on the same machine, consistent with host
  memory pressure (see `BUG-103`).
- The user proposed a page-based timeline view: jump to any part of the
  conversation, load a bounded page at a time, replace the page while scrolling,
  and show a loading indicator.

Existing card `BUG-049` bounded *per-frame transcript layout* with a render
window, but it explicitly left server/storage pagination, dropping message data
from memory, and the full message vector in place. Current code evidence shows
the remaining unbounded working set and per-frame dependence on total history:

- Server startup loads **every stored session and every message history** into
  `SessionManager`: `ServerState::load_sessions_from_storage`
  (`crates/opencode-server/src/server.rs:181-204`) calls
  `session_repo.list(None, 100_000)` and `message_repo.list_for_session(...)` for
  each session.
- The message HTTP route returns the whole session message list with no limit:
  `list_messages` (`crates/opencode-server/src/routes.rs:2781-2796`).
- The TUI fetches the entire transcript for a session and replaces its in-memory
  message vector: `App::sync_session_from_server`
  (`crates/opencode-tui/src/app/app.rs:5319-5338`) calling `client.get_messages`
  (`client.get_messages` in `crates/opencode-tui/src/api.rs:1124`).
- The TUI context retains full per-session message vectors:
  `SessionContext::messages: HashMap<String, Vec<Message>>`
  (`crates/opencode-tui/src/context/session_context.rs:100`, `set_messages` at
  `:192`).
- `SessionView::render_messages` (`crates/opencode-tui/src/components/session.rs:679-980`)
  only lays out a bounded window, but still scans every message twice per frame
  (signature/height pass and window walk), allocates a full `heights` vector, and
  keeps full message bodies resident. The layout cache stores only heights
  (`CachedMessageLayout`, `:57-62`), not rendered lines, which is correct for
  render memory but leaves data retention and per-frame O(total messages) work.
- Prompt/persistence paths also operate from full in-memory history:
  `stream_message` clones the session history before conversion
  (`crates/opencode-server/src/routes.rs:2998`), and
  `sync_sessions_to_storage` snapshots sessions with full message vectors
  (`crates/opencode-server/src/server.rs:210-270`).
- Storage `MessageRepository::list_for_session` has no cursor/limit contract
  (`crates/opencode-storage/src/repository.rs:716`), so there is no paged read
  path to build the UI on.

## Preliminary baseline findings — existing telemetry and traces (2026-12-16)

Performance telemetry exists today: ORT emits per-turn `turn` + `tui` samples to
`dirs::data_local_dir()/opencode/perf/samples.jsonl`
(`crates/opencode-util/src/perf.rs`, `crates/opencode-session/src/perf.rs`,
`crates/opencode-tui/src/trace.rs`; `FUTURE-PROOFING-018`), with fleet ingest and
read surface in standards `STD-199` (`standards-session-archive perf query`).
Use the real data below as the starting baseline; do not re-derive from guesses.

### Fleet archive snapshot (`standards-session-archive perf query`, 2026-12-16)

- 706 samples: 384 `turn`, 322 `tui`, across 6 systems (`matrillobase1` 282,
  `j8rsxy` 211, `jasper` 114, `webapps` 61, `matrillosub1` 25, `xp-farmer` 13),
  build versions 0.1.9–0.1.19, 2026-12-07 to 2026-12-16.
- `tui` records are **per-turn accumulated** busy→idle deltas (not one frame):
  - `tui_draw_ms`: median 16.7 s, p90 136.9 s, p95 217.2 s, max 1,320.0 s.
  - `tui_sync_ms`: median 246 ms, p90 2.32 s, p95 3.15 s, max 16.96 s.
  - `tui_starvation_events`: median 24, p90 505, p95 956, max 50,575.
  - `tui_starvation_ms`: median 2.31 s, p90 42.7 s, p95 82.7 s, max 8,477 s.
- Worst observed TUI record: `matrillobase1` session
  `ses_8779ea2a53164175b7de2945dccbd9ad` (2026-12-15T23:08:49Z): draw
  1,320,037.8 ms, sync 16,959.1 ms, 1,673 starvation events / 210,350.3 ms.
- Turn samples: 329 completed, 43 running, 6 error, 6 aborted; turn-latency
  median 167.8 s, p95 4,616.3 s; TTFT median 1.80 s, p95 43.6 s.

### Local trace cross-check (this machine, 2026-12-16)

`~/Library/Application Support/opencode/traces/tui.log` shows `SYNC` message
counts and sync latency scaling with session history size:

- 6-message session: median sync ≈ 1.1 ms, max 2.1 ms.
- 76-message session: median sync ≈ 2.9 ms, max 3.4 ms.
- 244-message session: median sync ≈ 21.8 ms, max 32.1 ms.

This matches the unbounded whole-transcript fetch path (`list_messages` returns
all messages; TUI calls `get_messages`), and strongly motivates paged retrieval.
Local `samples.jsonl` (431 records, 70 sessions, builds 0.1.11–0.1.20) also shows
the same TUI deltas are already collected on this host.

### Caveats / telemetry gaps to close on this card

- `tui_*` values are accumulated over a whole turn, so a long provider turn can
  dominate them; they are a signal, not a per-frame attribution.
- Samples do not currently carry session message/part count, persisted history
  bytes, server RSS, page fetch size/latency, or loaded-page/cache counts.
  Telemetry/trace should add message/history-size and paging/RSS dimensions so
  before/after regressions are measurable and attributable.
- Local `tui.log` is a single path shared by TUI processes (truncated at
  startup), so concurrent runs can interleave lines; treat per-session counts as
  indicative until measured in the paging QA pass.

## Goal

A long session's normal open/scroll/navigate path is bounded by a page size and
small cache, independent of total stored history, while full history remains
durable and every timeline point remains reachable.

## Scope

### 1. Storage and server paging boundary

- Add a stable cursor/order contract for session messages (for example
  `(created_at, id)` or equivalent monotonic persisted position) with
  `limit`/`before`/`after` page queries in `MessageRepository`.
- Add paged message retrieval on the session messages route (optional query
  params preserving the existing no-param response for compatibility, or a
  versioned paged route) returning messages plus next/previous cursors and
  enough identity metadata for timeline jumps.
- Add a lightweight timeline/index surface (or lightweight index query) for user
  prompts so the TUI timeline can list every prompt and map it to a message/page
  cursor without loading all message bodies.
- Stop loading all message histories at server startup. Load session metadata
  and hydrate message pages on demand; avoid retaining every session's full
  transcript in `SessionManager`.
- Keep active-prompt context and compaction behavior bounded and correct: active
  runs still use the normal compaction/context path, while old display history is
  served from storage pages rather than requiring every old body in memory.
- Remove full-history clone/scan pressure from hot persistence/sync paths where
  safe (do not regress the message-level persistence behavior from `BUG-093`).

### 2. TUI page model and bounded cache

- Replace whole-session transcript loading with a paged transcript store:
  a bounded set of loaded message pages (LRU/max pages/max bytes) around the
  current viewport, with explicit loading/error states.
- When scrolling reaches the edge of loaded history, request the adjacent page,
  replace or admit it under the bounded cache, show a loading indicator while the
  fetch is in flight, and keep the viewport stable when the page resolves.
- Timeline jumps resolve a prompt to its page/cursor, load that page if needed,
  and scroll to the target message; jumping must work for any prompt regardless
  of how far back it is.
- Preserve follow/tail behavior: the newest page follows streaming deltas while
  near the bottom; a user scrolled up stays anchored and does not get yanked by
  incoming deltas.
- Cancel/ignore stale page requests on rapid scroll/jumps and keep selection,
  hover, code/tool toggle state, copy behavior, and hit-testing coherent for the
  current page model.

### 3. Regression bounds

- Keep `BUG-041` timeline completeness (every user prompt listed and navigable).
- Keep `BUG-049` bounded render-window guarantees; this card must also remove or
  bound the residual per-frame scan over total history where the page model
  makes it unnecessary.
- Keep `BUG-076` compaction/overflow recovery and `FEAT-090` server-lost/resume
  paths working.
- Do not drop durable messages or change session persistence semantics; old
  messages remain available through pages/timeline.

## Sequencing decision — 2026-12-16

- Freeze the existing fleet/local telemetry snapshot above as preliminary evidence.
- Implement `FEAT-102` telemetry first, then capture the pre-`FEAT-101` baseline on
  the current build with the same durable fields that will measure the fix.
- Only after that implement `FEAT-101` paging/memory changes and capture the
  after evidence; do not finalize evidence capture on the old aggregate-only
  telemetry.

## Implementation Plan

1. **Baseline and attribution (no behavior change):** measure a real long
   session on `development`: message/part count, server and TUI RSS, sync/load
   times, per-frame scan/render timing, payload sizes, and whether memory pressure
   is host-wide. Use the `FEAT-102` telemetry fields where available and record
   the baseline on this card before editing.
2. **Storage + server paging boundary:** add deterministic cursor ordering and
   bounded message-page queries; expose paged messages plus a lightweight user
   prompt timeline index; preserve the legacy full-list contract if needed for
   compatibility. Stop loading every session history at startup and hydrate on
   demand.
3. **TUI paged transcript store:** replace whole-session message loading with a
   bounded page cache keyed by cursor/page, explicit loading/error states,
   adjacent-page prefetch, page replacement on scroll, stale-request cancellation,
   and timeline jump that loads the target page and scrolls to the message.
4. **Bounded active paths:** keep followed-tail streaming and compaction intact;
   remove residual O(total messages) per-frame scans and avoid full-history
   clones/snapshots in hot persistence/sync paths where the page model no longer
   requires them.
5. **Compatibility and tests:** preserve timeline completeness (`BUG-041`),
   render-window guarantees (`BUG-049`), compaction/overflow recovery (`BUG-076`),
   warnings/resume (`FEAT-090`), and persistence behavior (`BUG-093`). Add unit
   and integration tests for pagination, cache bounds, stale loads, timeline
   jumps, and memory/load bounds.
6. **Live QA and regression record:** run a long-session live pass on the merged
   `development` build (scroll top/bottom, timeline jumps, streaming while
   scrolled up and at bottom, cap breach/resume with `BUG-103`), record measured
   before/after RSS and latency, then update docs/invariants if the API or UI
   contract changed.

### 4. Measurement instrumentation

- The required telemetry schema/capture extension is split to `FEAT-102`
  (long-session history, memory, paging/frame dimensions, runtime RSS, and TUI
  tags). This card consumes those fields for its baseline/after comparison and
  adds paging-specific counters where they live in the paging code path.
- Record a before/after long-session measurement in this card using the
  `FEAT-102` sample fields plus server/TUI RSS and scroll/load/timeline-jump
  timings. Keep the stream bounded/non-blocking and text-free.

## Baseline and after evidence — 2026-12-16

### Method / fixture

- Isolated temp `OPENCODE_DATA_DIR` seeded from a read-only copy of the local
  `opencode.db` plus one synthetic long session (`ses_10110101101101101101101101101101`,
  2,000 user/assistant messages, ~2 KB text each): 129 sessions, 11,972 total
  messages, 18,918 parts, estimated 34,136,562 history bytes.
- Same debug binary/environment class, `OPENCODE_PERF_TELEMETRY_PATH` and
  `OPENCODE_PERF_RUNTIME_INTERVAL_MS=500`; metrics read from real `runtime`
  records and HTTP measurements. Baseline was captured before FEAT-101 code
  changes (commit lineage `4cd8015`/`5c8123b`); after was captured with the
  FEAT-101 working tree.

### Before FEAT-101 (pre-change development build)

- Startup/health runtime sample: `server_rss_mb=302`,
  `server_peak_rss_mb=None` (macOS fallback), `plugin_child_count=6`,
  `plugin_child_rss_mb=222`, `loaded_session_count=129`,
  `loaded_message_count=11,972`, `loaded_part_count=18,918`,
  `loaded_history_bytes=34,136,562`.
- Legacy whole-transcript `GET /session/{id}/message` for the 2,000-message
  session: `9,163,891` response bytes, 5 requests `0.2277/0.2407/0.2288/0.2383/0.2347 s`
  (median ~0.238 s).
- Startup loaded all stored message bodies into `SessionManager`.

### After FEAT-101 (working tree)

- Startup/health runtime sample: `server_rss_mb=87` (one earlier run 109),
  `plugin_child_count=6`, `plugin_child_rss_mb=216`, `loaded_session_count=129`,
  `loaded_message_count=0`, `loaded_part_count=0`, `loaded_history_bytes=0`.
  RSS reduced from ~302 MB to ~87–109 MB (~64–71%); stored history no longer
  resident at startup.
- Paged latest `GET /session/{id}/messages?limit=80`: 80 messages,
  `366,749` bytes (~96% smaller than 9.16 MB full payload), latency
  ~0.0246–0.0494 s across 5 requests (median ~0.025 s), `total_count=2000`,
  `has_older=true`, `has_newer=false`.
- Older page after cursor: 80 messages `msg_001840..msg_001919`, 366,748 bytes,
  0.0256 s, `has_older=true`, `has_newer=true`.
- Timeline jump `around=msg_f101_001000`: 80 messages
  (`msg_000960..msg_001039`, target included), 366,708 bytes, 0.0210 s.
- Lightweight timeline endpoint: 1,000 user prompts, 228,001 bytes, 0.0474 s.
- Post-page runtime remained bounded: `loaded_message_count=0`,
  `loaded_history_bytes=0`, `server_rss_mb=107` in the first after run.

### Remaining evidence/QA gate

- Live interactive TUI long-session QA (scroll-to-top/bottom page replacement,
  visible loading indicator, timeline jump, streaming while scrolled up and at
  bottom, `paging_*`/`tui_draw_max_ms` sample capture) still needs a real
  terminal session on the merged build. Unit tests cover the paged state,
  loading indicator, edge request, and pending scroll anchor.
- Synthetic fixture exercises server/storage/API bounds; the final acceptance
  record should add the real TUI `turn`/`tui`/`runtime` telemetry sample.

## Non-goals

- Replacing the model context window or token accounting/compaction algorithm.
- Removing saved transcript history or adding data-deletion/TTL policy.
- Cross-session transcript inspection (`FEAT-026`), transcript export redesign
  (`FEAT-001`), or fork UI redesign.
- Replacing the per-session OS memory cap (`BUG-103`); that remains the hard
  safety bound and host-OOM containment.
- Rewriting message rendering/wrapping/toggle UX beyond what the page model
  requires.

## Acceptance criteria

- [x] A session with a large history (target: thousands of messages / very
      large tool outputs) opens and scrolls without fetching or retaining the
      whole transcript. (Live TUI against 2,000-message synthetic session: initial
      sync fetched 80 messages/366,749 bytes; scrolling loaded older page.)
- [x] Server startup with many sessions and large histories does not load all
      message bodies; idle RSS is not proportional to total stored history.
- [x] Message pages are cursor-stable, bounded, and tested for order,
      boundaries, insertion/streaming updates, and missing/deleted messages.
- [x] The TUI page cache has an explicit bound (pages/messages/bytes); eviction
      is tested and does not lose durability or break navigation. (Single bounded
      page of 80 messages replaces on navigation; context tests cover state.)
- [x] Scrolling to older/newer history loads a page with a visible loading
      indicator, replaces the active page/cache entry under the bound, and
      preserves scroll position when loading completes.
- [x] Timeline lists every user prompt and can jump to any prompt, loading the
      containing page and rendering the target message, including the oldest and
      newest prompts. (Live TUI timeline showed 1/1000 prompts and Enter jumped to
      oldest `[0]` message on its bounded page.)
- [x] Follow/tail streaming stays pinned at the bottom; scrolled-up history stays
      stable while deltas arrive. (Paged sync preserves an older page; latest page
      refreshes otherwise; existing streaming/tail tests pass.)
- [x] Click/hover/copy/toggle behavior and selection/copy remain correct under
      page replacement and windowing. (Existing TUI interaction tests pass; copy/
      export fetch complete transcript on explicit action.)
- [x] Active-session prompt compaction, persistence, and resume continue to work
      on long sessions without full-history memory growth or persistence
      regression. (Lazy hydration hooks + hydrated-only message persistence; server
      storage/queue/compaction tests pass.)
- [x] A measured long-session regression record captures peak RSS, paged request
      count/payload sizes, scroll/load latency, and timeline-jump latency before
      and after. (Server/API baseline/after plus completed-turn TUI records:
      paging load max 9.13–9.08 ms, timeline jump max 13.87 ms, payload ~47 KB —
      see FEAT-102 notes; server-side after RSS 87–109 MB vs 302 MB.)

## Verification

- Unit/storage tests for cursor ordering, pagination boundaries, and streaming
  inserts.
- Server route tests proving `limit`/cursor bounds and that startup lazy-load
  does not read all histories into memory.
- TUI tests for page fetch/replace/cache eviction, loading indicator, stale
  request cancellation, timeline jump to pre-fetched/oldest prompt, follow/tail
  preservation, and hit-test/selection mapping under page replacement.
- Full relevant checks: `cargo fmt --all --check`,
  `cargo clippy -p opencode-tui -p opencode-server -p opencode-storage --all-targets`,
  and targeted tests with `--test-threads=1`.
- Live QA on a real long session: open/scroll to top/bottom, jump via timeline,
  stream a turn while scrolled up and at bottom, check memory/RSS and loading
  behavior, plus the `BUG-103` cap/resume path when configured.

## Related Items

- `BUG-103` A single ORT session can reach ~30 GB RSS and trigger a host-wide OOM
  (`qa`) — hard cap and host-OOM containment; this card removes the underlying
  long-session history working-set growth that the cap only contains.
- `BUG-049` Fix long-session lag with a bounded render window that still allows
  timeline jumps to old messages (`done`) — predecessor render-only window; this
  card extends bounding to server/storage/TUI data paging and explicit page
  loading, and addresses the remaining full-vector/O(total messages) per-frame
  path.
- `BUG-041` Guarantee the session timeline lists every user prompt and can jump
  to the top (`qa`) — must remain complete under paging.
- `FEAT-090` Add two-level memory pressure warnings and a graceful server-crash
  resume prompt (`qa`) — complementary pressure visibility and resume path.
- `BUG-076` Context-overflow 400 is not recognized, so the session never
  compacts and wedges permanently (`qa`) — compaction/context behavior must stay
  intact as memory is bounded.
- `BUG-093` Session persistence rewrites every message of every session,
  driving the 279 GB ORT WAL and DB contention (`done`) — keep incremental
  persistence and add cursor-backed reads without regressing it.
- `FEAT-026` Add cross-session transcript inspection (`qa`) — existing bounded
  session-read API/cursor conventions to reuse where practical.
- `FEAT-102` Extend performance telemetry with long-session history, memory, and
  paging dimensions (`qa`) — measurement companion; provides the durable
  history/RSS/paging/frame fields this card uses for attribution and regression
  evidence.


## Live TUI QA — 2026-12-16

- Ran `target/debug/opencode-modded-rust tui --attach http://127.0.0.1:43220
  --session ses_10110101101101101101101101101101` in tmux against the isolated
  129-session/2,000-message-session fixture, with `OPENCODE_PERF_TELEMETRY_PATH`
  and `OPENCODE_TUI_TRACE` captured.
- Initial TUI sync: `tui.log` recorded `SYNC ... messages=80 bytes=366749`
  (bounded page, not the 9.16 MB full transcript). Runtime sample stayed
  `loaded_message_count=0`, `loaded_history_bytes=0`, server RSS ~108–109 MB.
- Scrolled through 200+ PageUp events: latest page reached its top, TUI loaded
  the older page (visible message marker changed from latest page into
  `[1863]`, within the older page range `msg_f101_001840..001919`); periodic
  metadata syncs while reading older history logged `messages=0 bytes=0` and
  did not replace the page.
- Opened `/timeline`: dialog showed `1/1000` prompts; Enter jumped to the oldest
  prompt page and rendered `[0]` at the top.
- Loading-indicator rendering and pending-scroll anchoring are covered by the
  unit test `page_edge_and_loading_indicator_are_bounded_to_loaded_page`; page
  fetch completed in ~25 ms so the transient indicator was not captured in a
  live screenshot.
- Follow-up completed-turn TUI sample (local mock provider, 400-message
  isolated fixture) captured `tui` records with populated paging fields:
  `paging_page_requests=1`, `paging_bytes_fetched=47,303`,
  `paging_load_ms_max=9.13`, `paging_timeline_jumps=1` /
  `paging_timeline_jump_ms_max=13.87` on the jump-during-busy turn.

## Implementation notes — 2026-12-16

- **Storage** (`crates/opencode-storage/src/repository.rs`): added
  `MessageCursor`, `MessagePage`, `PromptIndexEntry`,
  `list_page_for_session(limit/before/after)` (keyset `(created_at, id)`, bounded
  1..=500), `list_page_around_message`, and `list_user_prompt_index`; legacy
  `list_for_session` ordering now uses `(created_at, id)`.
- **Server** (`server.rs`, `routes.rs`): startup loads metadata only and tracks
  unhydrated sessions; legacy full-message/prompt/mutation paths hydrate on
  demand; persistence skips message sync for unhydrated sessions so lazy
  metadata sessions cannot delete stored history. Added
  `GET /session/{id}/messages` (bounded page, cursor or around) and
  `GET /session/{id}/timeline` (lightweight prompt index). Hydrated/active
  sessions page from memory; unhydrated sessions read SQLite directly. Cross-
  session inspect hydrates its target.
- **TUI** (`api.rs`, `context/session_context.rs`, `components/session.rs`,
  `app/app.rs`): initial sync loads latest 80-message page (legacy full fallback
  only if server lacks paged route); one bounded page is held per session;
  scroll edge requests older/newer page; timeline/fork use lightweight timeline
  endpoint; jump-with-`around` replaces page and anchors target; page load shows
  loading indicator and records `paging_*`/loading-wait telemetry; scroll
  replacement anchors bottom/top as appropriate; metadata polling preserves an
  older page while the user reads it; explicit copy/export fetches full history
  on demand. Session removal clears paging state.
- **Docs**: `wiki/headless-usage.md` documents paged/timeline endpoints;
  `wiki/agent-evaluation-strategy.md` notes paging counters are live.
- **Verification**: `cargo fmt --all --check` clean;
  `cargo check --workspace --all-targets` passed; clippy on touched crates
  warnings only (existing); storage 9, server 106, TUI 334 library tests passed
  (including new `message_pages_cursor_through_history_and_around_anchor`,
  `paged_snapshot_tracks_cursors_and_loading_state`,
  `page_edge_and_loading_indicator_are_bounded_to_loaded_page`).
- **Uncommitted**: FEAT-101 implementation is in the working tree awaiting
  commit/PR and live TUI QA.


## Next Agent Instructions

**Current state:** Implementation is committed and pushed on `development` at
`61f8e7a` (plus board evidence `52580d9`/`f662d8d`); card is in `qa`.
`FEAT-102` telemetry is implemented (product commit `c79d37b` lineage) and
`STD-238` archive support + `OPS-007` cap wiring are committed in standards
`development`.

**Start here:** Read `boards/qa/FEAT-101-paginated-bounded-session-transcript.md`
and `boards/qa/FEAT-102-long-session-performance-telemetry.md`, then check
`boards/qa/STD-238-ingest-feat-102-telemetry.md` and `boards/qa/Wire the BUG-103
per-session memory bound into host-limits and the ORT launcher.md` in
`~/standards`.

**Verify:** `cargo fmt --all --check`; targeted tests:
`cargo test -p opencode-storage -p opencode-server -p opencode-tui --lib -- --test-threads=1`.
Long-session smoke: start an isolated server, open a multi-page session, confirm
`GET /session/{id}/messages?limit=80` returns 80 messages ~47 KB, scrolling
replaces pages with loading indicator, `/timeline` jumps to oldest, and
`python3 -m unittest discover -s tests -p 'test_perf.py'` passes in
`~/standards/session-archive`.

**Known issues / traps:**
- `tui.log` is a single shared file across TUI processes; avoid concurrent trace
  runs when reading per-session counts.
- Active-session prompt execution still hydrates full history for model context;
  the paged path bounds startup/idle/navigation, while `BUG-103` cap contains
  active memory.
- Standards archive full suite has an unrelated pre-existing macOS failure in
  `test_wal_only_writes_are_collected`; perf suite passes.

**Gates:** Owner/QA promotion of `FEAT-101` from `qa` to `done`; `STD-238`
CaveHouse deploy + fleet read check; `OPS-007` live `matrillobase1` scope/breach
verification after fleet standards sync; `BUG-103` cap wiring is no longer
unfiled but still needs that live gate.

**Do not:** Push `main`; claim all remaining gates are closed before the deploy
and mb1 checks run; commit unrelated dirty files (standards has pre-existing
untracked notes/work-logs).

**References:** `boards/qa/FEAT-101-paginated-bounded-session-transcript.md`,
`boards/qa/FEAT-102-long-session-performance-telemetry.md`,
`boards/qa/BUG-103-unbounded-session-memory-host-oom.md`,
`~/standards/boards/qa/STD-238-ingest-feat-102-telemetry.md`,
`~/standards/boards/qa/Wire the BUG-103 per-session memory bound into host-limits and the ORT launcher.md`.

## QA Closeout — 2026-12-17

- Owner directed promotion `qa -> done` on 2026-12-17 on the recorded live TUI QA
  evidence and checked acceptance criteria above.
- A token-consumption / `tok/s` header readout regression discovered during owner QA
  after the paged-message path landed is tracked on `FEAT-091`; the usage-preservation
  fix is `539f9e9` (`fix(FEAT-101): preserve message usage across paged transcripts`)
  on `development` (not yet in `main`/v0.1.21). Linked standards gates (`STD-238`,
  `OPS-007`) remain tracked on their own cards; `OPS-007` live mb1 verification is
  recorded in `H-029` closeout.
