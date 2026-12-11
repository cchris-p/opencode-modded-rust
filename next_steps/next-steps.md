# Where We Left Off - 2026-12-11

## Where We Left Off
The v0.1.13 release blocker is resolved and the two QA-lane cards are closed:

- **`INFRA-018`** (`done`) — self-hosted `oizg-mac-1` macOS fallback verified;
  `v0.1.13` published (PR #246, Release `48718725470`) and deployed fleet-wide
  (`72ba5cf`, all `ok / verified`).
- **`FUTURE-PROOFING-018`** (`done`) — TUI tok/s footer owner-QA'd; emitter merged
  in PR #235.
- **`STD-199`** in `~/standards` is now **implemented and in `qa`** (PR #39,
  `dad1c5d`): ORT perf delta collection, standalone `perf_samples` /
  `perf_ingest` / `perf_rollups` tables, `perf query` / `perf rollup`, and a
  `standards-sync` rollup step. 156 tests pass (9 new).

## Handoff Archival Audit (2026-12-11)
`H-027` is already archived. The remaining three handoffs still cannot be
archived:

- **`H-023`** — `FEAT-082` §2/§3 parked pending an owner refinement pass;
  `DECISION-011/018` still `todo`. → not done.
- **`H-025`** — `SCOPE-020` + `DECISION-019` + `DECISION-003..006` owner-gated in
  `todo`. → not done.
- **`H-026`** — both halves merged; `STD-199` is `qa`. One fleet
  `standards-sync --apply-all` pass is needed to ship/index real samples and
  generate the archive rollup report before `STD-199 -> done` and archiving.

## Needs Human Intervention
- **`STD-199` / H-026 fleet validation** — run one fleet
  `standards-sync --apply-all` (this is the normal sync path, no owner spend);
  then reconcile counts and close.
- **`SCOPE-020` -> `DECISION-019`** — owner ScopeMux live-usage/QA gate, then
  DECISION confirmation; blocks all `DECISION-*` (`H-025`).
- **`FEAT-082` refinement** — owner-parked §2/§3 pending a session-data
  refinement pass (`H-023`).
- Stale `qa`/`hold`/`refinement` cards (`bd -ca`): owner QA/clearance.

## Doing Review
- No cards in `doing`. Active frontier is validating/rolling up `STD-199` on the
  fleet, then closeout.

## Recommended Order
1. **Fleet `standards-sync --apply-all`** — ships every ORT machine's new perf
   delta, runs archive `index` + `perf rollup`, writes `<archive-root>/perf-rollup.md`.
2. **Reconcile + close `STD-199`** — `perf query --system <host>` against each ORT
   source buffer, confirm rollup rows, move `STD-199 qa -> done`, then archive
   `H-026`.
3. **`FEAT-082` refinement** — refine the boards surface, unblock §2/§3 (`H-023`).
4. **Owner gates** — pass `SCOPE-020` then `DECISION-019` (`H-025`).

## Best Next Step
- Run the fleet analytics pass: `~/standards/standards-sync --apply-all`. It is
  the same sync every machine already runs; it will now also collect perf deltas
  and produce the perf rollup. Then reconcile `STD-199` and archive `H-026`.

## Completed
- 2026-12-11: `STD-199` perf-telemetry archive ingest/rollup implemented in
  `~/standards` (PR #39, `dad1c5d`), card `qa`.
- 2026-12-11: `INFRA-018` and `FUTURE-PROOFING-018` QA-passed and moved to `done`;
  `v0.1.13` published and deployed fleet-wide (`72ba5cf`).
- 2026-12-10: Archived superseded `H-027`.
- 2026-12-10: `BUG-092`/`BUG-093` fixed builds merged, released in v0.1.13,
  deployed.

## Notes
- Session role: `agent-1`.
- The report generator writes `<archive-root>/perf-rollup.md` by default and
  accepts `--report <path>` to also write a checkout copy for committing.
