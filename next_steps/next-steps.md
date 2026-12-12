# Where We Left Off - 2026-12-11

## Where We Left Off
The v0.1.13 release blocker is resolved and the two QA-lane cards are closed:

- **`INFRA-018`** (`done`) — self-hosted `oizg-mac-1` macOS fallback verified;
  `v0.1.13` published (PR #246, Release `48718725470`) and deployed fleet-wide
  (`72ba5cf`, all `ok / verified`).
- **`FUTURE-PROOFING-018`** (`done`) — TUI tok/s footer owner-QA'd; emitter merged
  in PR #235.
- **`STD-199`** in `~/standards` is **`done`** (PR #39 + #40): ORT perf delta
  collection, standalone `perf_samples`/`perf_ingest`/`perf_rollups` tables,
  `perf query`/`perf rollup`, a `standards-sync` rollup step, and an automated
  package push to the access-only archive host. 157 tests pass (10 new).

## Handoff Archival Audit (2026-12-11)
`H-027` and **`H-026`** are archived. Two handoffs still cannot be archived:

- **`H-023`** — `FEAT-082` §2/§3 parked pending an owner refinement pass;
  `DECISION-011/018` still `todo`. → not done.
- **`H-025`** — `SCOPE-020` + `DECISION-019` + `DECISION-003..006` owner-gated in
  `todo`. → not done.

`H-026` completed: `FUTURE-PROOFING-018` and `STD-199` both `done`; a green
fleet pass shipped real perf from `j8rsxy`, `matrillobase1`, and `webapps`
(`perf_samples=73`, `perf_ingest=5`, `perf_rollups=35`) and
`perf-rollup.md` is populated.

## Fleet Pass (2026-12-11, second run: 8 pass / 3 skip / 0 blocker)
All active machines passed; skips are `webappssub1`/`webappssub2` (disabled) and
`moldavite` (pending). The archive-host package push ran automatically
(`cavehouse already current`) and maintenance indexed 12 snapshots, rolled up
perf, and pruned 2 raw snapshots.

Data-quality follow-ups — **resolved 2026-12-12** (standards PR #41):
- **`j8rsxy`** — the ORT store was valid; a live WAL checkpoint made the
  read-only inspection flap. `validate_source_schema` now retries. ORT session
  history collects again (65 sessions ingested) and its perf keeps shipping.
  Note: `j8rsxy`'s `~/standards` has two uncommitted files (`.env.example`,
  `docs/ai-provider-keys.md`), so it cannot pull #41 yet; its current code still
  ships ORT/perf. Owner should reconcile those edits.
- **`panda-express`** — the vanilla-path DB is a newer OpenCode **V2** schema
  (`session_v2`/`session_message`/`session_part`). The collector now reports it
  as `unsupported` (skipped) instead of `invalid`; ORT is unchanged. Archiving V2
  sessions would need a separate schema adapter.

## Needs Human Intervention
- **`SCOPE-020` -> `DECISION-019`** — owner ScopeMux live-usage/QA gate, then
  DECISION confirmation; blocks all `DECISION-*` (`H-025`).
- **`FEAT-082` refinement** — owner-parked §2/§3 pending a session-data
  refinement pass (`H-023`).
- Stale `qa`/`hold`/`refinement` cards (`bd -ca`): owner QA/clearance.

## Doing Review
- No cards in `doing`. Active frontier is the decision-layer owner gates and the
  `FEAT-082` refinement.

## Recommended Order
1. **`FEAT-082` refinement** — refine the boards surface, unblock §2/§3 (`H-023`).
2. **Owner gates** — pass `SCOPE-020` then `DECISION-019` (`H-025`).
3. **Optional** — a V2 OpenCode schema adapter so `panda-express`'s newer store
   archives too (currently reported `unsupported` and skipped).

## Best Next Step
- The perf telemetry program is complete and syncing fleet-wide. The remaining
  product work is owner-gated: refine `FEAT-082` (§2/§3) or pass the
  `SCOPE-020` -> `DECISION-019` decision-layer gate.

## Completed
- 2026-12-12: Fixed the `j8rsxy`/`panda-express` per-harness `invalid` results
  (standards PR #41): j8rsxy ORT store retried and now collects (65 sessions
  ingested); panda V2 schema reported `unsupported` instead of `invalid`.
- 2026-12-11: Green fleet pass (8 pass / 3 skip / 0 blocker); `STD-199` perf now
  ingests `j8rsxy`/`matrillobase1`/`webapps` (73 samples, 35 rollups) and the
  access-only archive-host deploy is automated (standards PR #40).
- 2026-12-11: `STD-199` perf ingest/rollup validated on the real archive; card
  `done`; `H-026` archived.
- 2026-12-11: `STD-199` implemented (PR #39) + field-allowlist hardening
  (`979077a`).
- 2026-12-11: `INFRA-018` and `FUTURE-PROOFING-018` QA-passed and moved to `done`;
  `v0.1.13` published and deployed fleet-wide (`72ba5cf`).
- 2026-12-10: Archived superseded `H-027`.
- 2026-12-10: `BUG-092`/`BUG-093` fixed builds merged, released in v0.1.13,
  deployed.

## Notes
- Session role: `agent-1`.
- The report generator writes `<archive-root>/perf-rollup.md` by default and
  accepts `--report <path>` to also write a checkout copy for committing.
