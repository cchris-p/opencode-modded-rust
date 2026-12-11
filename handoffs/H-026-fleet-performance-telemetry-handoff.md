---
id: "H-026"
title: "Fleet-wide performance telemetry (ORT emitter + archive ingest) - Handoff"
status: "in-progress"
created: "2026-12-07"
updated: "2026-12-11"
owner: ""
target: "development"
blocked_reason: ""
needs_human: ""
items: ["FUTURE-PROOFING-018", "STD-199"]
---

# Fleet-wide performance telemetry - Handoff

## Objective

Implement continuous fleet-wide performance telemetry for the ORT harness end to
end: ORT emits per-turn performance samples (decode tok/s, TTFT/prefill,
turn/step latency, tokens/cache/cost, provider errors, TUI trace signals, GPU
host resources, local GPU endpoint timing) and the standards-owned central
session archive ingests, rolls up, and reports them — plus a user-facing tok/s
readout in the TUI.

Two cards, two repos, one ordered implementation:

- **`FUTURE-PROOFING-018`** (this repo) — ORT emitter + TUI readout.
- **`STD-199`** (`~/standards`) — archive schema / ingest / rollup / report.

Both cards are fully refined (no open questions). This handoff is the
implementation runbook.

## Readiness definition (this handoff's done state)

- [x] `FUTURE-PROOFING-018` implemented, verified (tests + live `ort`), and in
      `qa` with evidence, including the emit contract documented. (Owner QA
      passed 2026-12-11; card now `done`.)
- [x] `STD-199` implemented: archive schema accepts ORT samples, collector
      ingests them, rollup + committed report exist, and the read CLI exposes a
      perf query; card in `qa` with evidence (PR #39, `dad1c5d`).
- [x] The two implementations agree on one documented sample contract (Phase A1).
- [x] No prompt/response text in any performance sample.
- [x] No commits to `main` in either repo.
- [ ] Fleet `standards-sync --apply-all` pass ships/indexes real samples and the
      archive-adjacent rollup report is generated on the archive host.

## Covered items and current state

- **`FUTURE-PROOFING-018`** (`done`, this repo) — emitter + TUI tok/s readout
  delivered (PR #235) and owner-QA'd.
- **`STD-199`** (`qa`, `~/standards`) — archive perf ingest/rollup/report
  delivered (PR #39, `dad1c5d`); awaiting a fleet sync pass for real-sample
  reconciliation and read-surface QA.

## Dependency and order

```
Phase A (ORT emit contract + emitter + TUI)   [FUTURE-PROOFING-018]
        |
        v  (consumes the A1 sample contract)
Phase B (archive schema + ingest + rollup)     [STD-199]
```

Rationale: Phase B ingests what Phase A emits, so the **sample contract (A1)
must be defined first**. B may scaffold its schema design in parallel once A1 is
written, but cannot ingest until A actually emits.

## Phase A — ORT emitter + TUI readout (`FUTURE-PROOFING-018`)

Work in `~/apps/opencode-modded-rust` on a branch from `development`
(`feature/FUTURE-PROOFING-018-perf-telemetry`), PR into `development`.

- **A1. Define the sample contract (gate for Phase B).** One structured
  per-turn record: fields, units, and the explicit **decode window**
  (first-token → last-token) for tok/s. Pick a concrete local store
  (a `perf_samples` table in the ORT local DB, or a JSONL file under the ORT data
  dir) and a schema version. Write it down on the card and in
  `wiki/agent-evaluation-strategy.md`.
- **A2. Emit in the prompt/session loop.** Capture provider usage
  (input/output/reasoning/cache read/cache write, cost), measure TTFT and the
  first→last-token span, per-step and per-turn latency, provider
  errors/retries/timeouts/`402`. Tag: hostname, harness, build version/commit,
  model, provider, workspace/repo, directory, session id, agent role, plan mode,
  thinking on/off, endpoint kind, target endpoint host.
- **A3. TUI trace correlation.** Surface `draw_ms`, `sync_ms`, starvation
  events from `crates/opencode-tui/src/trace.rs` into the turn sample **without**
  requiring `OPENCODE_TUI_TRACE` to be set.
- **A4. Local endpoint + GPU host sampling (ORT pushes from caller).** When the
  turn hits a local endpoint (Ollama / llama.cpp), capture cold vs warm prefill
  and decode; sample VRAM used/total, GPU utilization, paging/WDDM cold-prefill
  events. Tag caller host **and** target endpoint host (cross-host case).
- **A5. TUI tok/s readout.** Show tok/s in the prompt footer next to the existing
  context/token usage (reuse `context_usage`).
- **A6. Kill switch.** `OPENCODE_PERF_TELEMETRY=0` env and
  `perfTelemetry.enabled=false` config; on by default.
- **A7. Non-blocking + privacy.** Collection must not add measurable turn
  latency; performance samples carry no prompt/response text.

**Verify (Phase A):**

```
SCOPEMUX_SKIP_NATIVE_BUILD=1 cargo check --workspace --all-targets
SCOPEMUX_SKIP_NATIVE_BUILD=1 cargo clippy -p opencode-session -p opencode-server -p opencode-tui --all-targets
cargo test -p opencode-session --lib && cargo test -p opencode-tui --lib
ort-build && ort   # long turn; confirm samples emitted + tok/s readout + kill switch
```

**Completion:** `FUTURE-PROOFING-018` → `qa` with the contract, tests, and a live
run recorded.

## Phase B — Archive schema / ingest / rollup (`STD-199`)

Work in `~/standards` (locate the archive collector implementation per `STD-063`
/ `STD-071`; branch + PR into `development` if it is code, or commit board/docs
directly on `development` if it is board/doc only).

- **B1. Locate the collector.** Confirm where the archive collector and
  `standards-session-archive` read CLI are implemented; record the path on the
  card. (Do not assume the standards repo holds the collector code.)
- **B2. Standalone `perf_sample` table(s).** Add alongside transcript tables;
  never merged with vanilla records. Collector copies the ORT local perf store via
  a consistent snapshot, append-only, re-upload only changes. **Never** have ORT
  write into the archive directly.
- **B3. Rollup.** Hourly rollups for recent data + a daily summary; write to an
  archive rollup table **and** a committed markdown report in the standards repo.
- **B4. Read surface.** Extend `standards-session-archive` with a performance
  query/rollup subcommand (single read surface per the invariant).
- **B5. Redaction/retention.** Apply `STD-075` (no text) and `STD-077` /
  `STD-101` retention to the new tables.

**Verify (Phase B):** ingest dry-run reconciles counts against the ORT source
buffer; `standards-session-archive` perf query returns rollups; the committed
report is generated; no prompt/response text present.

**Completion:** `STD-199` → `qa` with reconciliation evidence and the report.

## Parallel-safe steps

- After A1 (contract) is written: B1 (locate collector) and B2 schema design can
  proceed in parallel with A2–A7.
- B3–B5 require A emitting real samples.

## Verification / completion gates

- Phase A complete only when a live `ort` turn emits a sample and the TUI shows
  tok/s, with the kill switch verified.
- Phase B complete only when an end-to-end ingest of at least one real ORT sample
  reconciles and a rollup/report is produced.
- Each phase moves its card to `qa`; do not promote to `done` without a recorded
  QA pass or explicit owner direction.

## Gates / do not

- Do **not** commit to or merge into `main`; `main` is release-only.
- Do **not** store prompt/response text in performance samples.
- Do **not** have ORT write directly into the archive (source stores read-only).
- Do **not** include vanilla sessions (excluded for now).
- Do **not** block the turn hot path with collection.
- Do **not** merge without the workflow's completion step / owner direction.

## Next Agent Instructions

**Current state:** both halves merged. `FUTURE-PROOFING-018` is `done`;
`STD-199` is `qa` (PR #39, `dad1c5d`). Remaining: one fleet
`standards-sync --apply-all` pass to ship/index real samples and generate the
archive rollup report, then QA `STD-199` and archive this handoff.
**Start here:** read `boards/todo/fleet-performance-telemetry-for-ort.md` and
`~/standards/boards/todo/ingest-ort-performance-telemetry-into-session-archive.md`,
then define the A1 sample contract.
**Branch:** `feature/FUTURE-PROOFING-018-perf-telemetry` from `development` in
`~/apps/opencode-modded-rust`; standards work per Phase B.
**Verify:** commands in Phase A / Phase B above.
**Known issues:** trace.rs sampling is currently gated by `OPENCODE_TUI_TRACE`;
correlating it per-turn without the env flag is new work. The archive collector
implementation location must be confirmed in B1.
**Gates:** each card exits at `qa`; owner/QA sign-off before `done`.
**Do not:** `main`, direct archive writes, prompt/response text in samples,
vanilla telemetry, hot-path blocking.
**References:** cards above; `wiki/harness-substrate.md`,
`wiki/agent-evaluation-strategy.md`, `invariants/centralized-session-archive.md`,
`STD-063`, `STD-071`, `STD-072`, `STD-075`, `STD-076`, `STD-077`, `STD-092`,
`STD-101`, `STD-188`.

## References

- `FUTURE-PROOFING-018` (this repo) — emitter + TUI.
- `STD-199` (`~/standards`) — archive ingest/rollup.
- `BUG-087` — predecessor (rendering rate), source card for this work.
- `FUTURE-PROOFING-007` — one-shot efficiency scoreboard; this is continuous.
- `FEAT-069` — Flameox host profiling (complementary).
- `invariants/centralized-session-archive.md`, `wiki/harness-substrate.md`,
  `wiki/agent-evaluation-strategy.md`.

## Completion

Progress (2026-12-11): both halves implemented and merged.

- `FUTURE-PROOFING-018` (this repo): PR #235, `done` after owner QA (TUI tok/s
  footer confirmed working).
- `STD-199` (`~/standards`): PR #39 (`dad1c5d`), `qa`. Adds ORT perf-sink
  collection (delta only), standalone `perf_samples`/`perf_ingest`/
  `perf_rollups` tables, `perf query`/`perf rollup`, and a `standards-sync`
  rollup step. Tests: 156 pass (9 new).

Remaining to archive this handoff:

1. Run one fleet `standards-sync --apply-all` so each ORT machine ships its perf
   delta and the archive host runs `index` + `perf rollup`.
2. Reconcile counts (`perf query --system <host>`) against the ORT source buffer
   and confirm `<archive-root>/perf-rollup.md` is populated.
3. Move `STD-199` `qa -> done` with that evidence; then archive `H-026`.

Do not archive until the fleet pass reconciles real samples.
