---
id: "FUTURE-PROOFING-018"
title: "Continuous fleet-wide performance telemetry for the ORT harness (tok/s and turn metrics)"
priority: "P2"
type: "feature"
area: "FUTURE-PROOFING"
spec: "wiki/harness-substrate.md"
status: "todo"
created: "2026-12-07"
---

# Continuous fleet-wide performance telemetry for the ORT harness (tok/s and turn metrics)

## Summary

Instrument the ORT harness to emit **real** performance telemetry (decode
tok/s, time-to-first-token / prefill, per-step and per-turn latency, tokens,
cache, cost, provider errors, TUI trace signals, GPU host resources, local GPU
endpoint timing) on every turn, on every machine, and ship it to the central
session archive for durable rollup, so performance can be tracked and improved
over time. Also add a user-facing tok/s readout in the TUI.

This is the continuous, fleet-wide counterpart to the one-shot
`FUTURE-PROOFING-007` efficiency scoreboard, and the follow-up to `BUG-087`,
which fixed the *rendering* rate (token-rate streaming) but did not measure the
*actual* throughput.

The archive half is split into standards card `STD-199`.

## Why this exists

`BUG-087` made streamed output render at token rate instead of in ~200ms refetch
chunks. That fixed the *feel*, but the product still has no evidence of the real
number it is optimizing: decode tokens/second, prefill latency, and per-turn
cost across the fleet. `FUTURE-PROOFING-007` is a manual, pinned scoreboard; it
does not track drift, regressions, or differences between machines, models,
providers, and local GPU endpoints.

The harness substrate treats efficiency as a first-class, non-absorbable axis
(`wiki/harness-substrate.md`, `wiki/agent-evaluation-strategy.md`). Efficiency
must be measured continuously, not best-effort per release.

## Scope (in scope) — slice 1

All of the following are **P0 for slice 1** (owner decision 2026-12-07):

- Emit a structured **per-turn performance sample** from the ORT runtime for every
  completed and aborted turn, on by default (continuous background collection).
- Capture and tag:
  - **Decode throughput (tok/s)** with an explicit decode window
    (first-token → last-token).
  - **Time to first token / prefill** where the provider exposes timing; a
    documented client-measurement fallback otherwise.
  - Tokens: input, output, reasoning, cache read, cache write.
  - Per-step and per-turn latency (p50/p95), tool-call round-trips.
  - Provider errors / retries / timeouts / `402` / quota.
  - Cache hit rate and cost per turn (extend the existing token/cost records).
  - **TUI trace signals** correlated to the turn (`draw_ms`, `sync_ms`, loop
    starvation gaps) without requiring users to set `OPENCODE_TUI_TRACE`.
  - **Local GPU endpoint** timing (Ollama / llama.cpp): cold vs warm prefill,
    decode tok/s.
  - **GPU host resources** during the turn: VRAM used/total, GPU utilization,
    paging / WDDM cold-prefill events.
- Dimension/tag every sample with: hostname, harness (`ort`), build
  version/commit, model + provider, workspace/repo, session id, agent role,
  plan mode, thinking on/off, local-vs-hosted endpoint, target endpoint host.
- Emit samples locally (buffered, non-blocking); the central session archive
  ingests them (`STD-199`).
- Add a **user-facing tok/s readout in the TUI** (owner decision 2026-12-07).

## Out of scope / non-goals

- **Vanilla OpenCode sessions** — explicitly excluded (owner decision
  2026-12-07). ORT-only; vanilla comparison remains a manual scoreboard.
- Archive schema, ingest, rollup, and report — owned by `STD-199`.
- Changing model/provider behavior or routing.
- A public leaderboard or a permanent benchmark platform.
- Storing prompt or response text in performance samples.
- Any third-party telemetry egress; the archive is local/fleet.
- Live dashboards/alerting in the first slice.

## Decisions (2026-12-07 owner refinement)

- **Sink ownership:** split — ORT owns emit (this card); standards owns archive
  schema/ingest/rollup/report (`STD-199`).
- **tok/s + TTFT timing source:** provider usage plus a client-measured
  first-token→last-token span; client-only fallback documented.
- **Local endpoint / GPU host probing:** ORT pushes from the caller host, tagging
  caller host **and** target endpoint host (handles cross-host Ollama/llama.cpp).
- **Rollup destination:** archive rollup table **plus** a committed markdown
  report (cadence/window detail in `STD-199`).
- **TUI:** add a user-facing tok/s readout in the prompt footer, next to the
  existing context/token usage, in the same slice.
- **Card identity:** stays under `FUTURE-PROOFING` (efficiency axis, ties to
  `FUTURE-PROOFING-007`), not a new observability area.
- **Emission:** continuous background, on by default; opt-out via
  `OPENCODE_PERF_TELEMETRY=0` and config `perfTelemetry.enabled=false`.

## Data model / sink

- **Source of truth (emit side):** ORT emits per-turn performance samples to a
  local performance store, non-blocking.
- **Aggregation:** the central **session archive** ingests the local store
  through the collector pass (standards-owned: `STD-199`, building on `STD-071`,
  `STD-072`, `STD-076`; redaction `STD-075`; retention `STD-077` / `STD-101`).
- **Local-first:** samples are written locally and only aggregated by the archive
  collector; no external upload.
- **Rollup:** `STD-199` produces per-host / per-model / per-provider summaries
  (archive table + committed report).
- **Existing signals to build on:** `crates/opencode-storage` token/cost columns
  (`tokens_input/output/reasoning/cache_read/cache_write`, `cost`) and
  `crates/opencode-tui/src/trace.rs` SAMPLE/STARVATION counters.

## Acceptance criteria (slice 1)

- [ ] Every completed and aborted ORT turn emits one structured performance
      sample, on by default, with all dimensions listed above.
- [ ] Decode tok/s and TTFT are computed from provider usage + an explicit
      documented client window (first token → last token).
- [ ] Turn/step latency, tokens, cache, and cost are captured per turn.
- [ ] Provider errors/retries/timeouts/`402` are captured.
- [ ] TUI trace signals are correlated to the turn without requiring
      `OPENCODE_TUI_TRACE`.
- [ ] Local GPU endpoint and GPU host resource samples are captured, with caller
      host + target endpoint tags.
- [ ] Samples land in the ORT local performance store and are consumable by
      `STD-199`'s collector ingest.
- [ ] A user-facing tok/s readout exists in the TUI.
- [ ] No measurable added turn latency; collection is non-blocking.
- [ ] No prompt/response text in performance samples.
- [ ] The method is documented in `wiki/agent-evaluation-strategy.md`.

## Resolved refinements

- Kill switch: `OPENCODE_PERF_TELEMETRY=0` env and `perfTelemetry.enabled=false`
  config.
- TUI readout: prompt footer, next to the existing context/token usage.
- No open questions remain on this card; move to `todo`/`doing` when scheduled.

## Related

- `BUG-087` Stream incremental output deltas for token-rate rendering parity —
  fixed the rendering rate; this card measures the real rate.
- `BUG-027` Session freezes during thinking mode — source of the TUI
  trace/SAMPLE instrumentation this card reuses.
- `BUG-049` Long-session lag with a bounded render window — render-side cost
  that telemetry should surface.
- `FUTURE-PROOFING-007` Build the harness efficiency scoreboard against vanilla —
  one-shot scoreboard; this is the continuous counterpart.
- `FUTURE-PROOFING-001` Future-proofing guidance epic.
- `FEAT-069` Profile ORT CPU hotspots with Flameox — host-side profiling that
  complements per-turn telemetry.
- `STD-199` (standards) Ingest ORT per-turn performance telemetry into the
  central session archive — the archive half of this work.
- `wiki/harness-substrate.md`, `wiki/agent-evaluation-strategy.md`.

## Dev Notes

- 2026-12-07: Created as a follow-up to `BUG-087` from an owner refinement pass.
  - Initial decisions: source `BUG-087`; sources = ORT sessions (all machines),
    GPU host resources, TUI trace/stall data, hosted providers, local GPU model
    endpoints; vanilla excluded; sink = central session archive; continuous
    background + rollup, local-first.
  - Second pass decisions: split archive work to `STD-199`; all slice-1 metrics
    P0; tok/s from provider usage + client span; ORT pushes local endpoint/GPU
    samples from caller; rollup = archive table + report; add TUI tok/s readout;
    keep card under `FUTURE-PROOFING`; continuous emission on by default.
  - Third pass decisions: kill switch = `OPENCODE_PERF_TELEMETRY=0` env +
    `perfTelemetry.enabled=false` config; TUI tok/s readout in the prompt footer.
- Fully refined; ready to schedule (`todo` → `doing`).
